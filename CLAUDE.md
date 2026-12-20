# AlphaDisk

Búsqueda instantánea de archivos (tipo Everything) y uso del disco (tipo WizTree) para Windows y Linux.
Tauri 2 + Rust + SolidJS 2.0 (`solid-js` + `@solidjs/web`, plugin `@solidjs/vite-plugin`). Diseño: `docs/es/specs/2026-11-24-alphadisk-design.md`.

## Estado

**Después de la 0.2.2 (04/12/2026, sin versión todavía):** el encabezado es una línea (título y ruta · estado
«Al día» · selector de disco) y debajo el cuadro de búsqueda a todo el ancho. `DiskCards` se mudó de `Header` a
`App`, debajo de la grilla y la leyenda: todos los discos en una sola línea (`flex-wrap`), cada uno con su nombre,
las etiquetas Total · Usado · Libre · % libre, las cifras (22 px) y la barra. Las capturas del README siguen con
el diseño anterior (`scripts/screenshots.mjs` busca Edge o Chrome de Windows).

**Después de la 0.2.1 (27/11/2026, sin versión todavía):** el encabezado es el mismo en las 8 pestañas: `DiskCards`
pasa a ser una tabla con una fila por disco («Todos» primero si hay más de uno) y las cifras lado a lado como widgets
(Total · Usado · Libre · % libre, columnas alineadas con `subgrid`, barra fina debajo). Se fue la cifra grande de lo
usado de las otras pestañas (mostraba otro número que Buscar) y el «N libres» de la derecha; Carpetas y el Mapa
ponen el tamaño de la carpeta al lado de la ruta (`.place-size`). El selector de disco va a la altura del título.
En `demo.html`, `?one` simula una PC con un solo disco.

**0.2.1 (27/11/2026):** Buscar abre con los discos en grande (`DiskCards.tsx`, lógica en `disks.ts`: «Todos» y cada
disco local sin Drive; total, usados, libres y % libre en verde ≥ 25 %, amarillo ≥ 10 %, rojo debajo; el % se
redondea para abajo para no contradecir el color; un disco solo no tiene «Todos») y, con el cuadro vacío, los 100
archivos más grandes de los discos locales indexados (comando `top_files` por disco, `large::top_files`: un montículo
por hilo, sin ordenar los 4 M archivos en cada cambio, y `mergeTop`). Pestaña
**Mapa** (la 8.ª, tipo WizTree plano): comando `treemap` (`tabs/treemap.rs`, ~4.000 bloques, lo chico va a un
«resto» por carpeta) y `src/map/` (`squarify`, `layoutMap`, `hitTest`) dibujado en canvas por `tabs/MapTab.tsx`.
Las pestañas ya no muestran números (los atajos 1–8 siguen). Sale por app-versions (ver «Actualizaciones entre PCs»).
Diseño `docs/es/specs/2026-11-26-alphadisk-0.2.1-design.md`, plan `…-0.2.1-plan.md`.

**0.2.0 (26/11/2026):** el índice ocupa 68,9 B por entrada en C: (312 MB, antes 495 MB) y las búsquedas son iguales
o más rápidas que en la 0.1. Hay compactación en sesiones largas, tamaños reales en modo lento, reintento de las
unidades que faltan y términos con `\` rápidos. Detalle en «Hecho en la 0.2»; la historia de la 0.1 sigue abajo.

Tareas 1 a 7 hechas: esqueleto, índice en memoria, recorrido de carpetas (modo lento), búsqueda, motor de
volúmenes, la interfaz base con la pestaña Buscar (las otras pestañas muestran «Próximamente») y el parser
NTFS puro (`src-tauri/src/index/mft/`: sector de arranque, runlists y registros FILE).
Tarea 8 hecha: el lector de la MFT (`index/mft/reader.rs`, `scan_mft`) y el mapa registro→entradas del
`Index`, probados con volúmenes sintéticos en memoria.
**Sin imagen NTFS de prueba, por decisión del usuario (25/11):** el lector de la MFT se verifica solo sobre el C:
real, elevado y de solo lectura (`tests/live_c.rs`, tarea 9). No crear discos virtuales ni formatear nada.
Tarea 9 hecha: elevación (`elevation.rs`: relanzar con `runas`, `--replace`), lectura de `\\.\C:`
(`index/mft/live.rs`: `VolumeHandle`, `VolumeReader`, `scan_volume`), modo MFT en el motor si está elevado +
NTFS + no nube (si falla, recorre), aviso «Modo lento (sin admin)» con el botón «Abrir como admin»,
`--bench <archivo>`, y la primera vez no indexa nada hasta «Empezar». Tests vivos elevados en C: pasados
(25/11): escaneo en 7,2 s, −0,22 % contra lo usado (números en `docs/es/Verification.md`). **La memoria no
cumple la meta**: 503 MB de índice para 4,77 M de entradas (~110 B por entrada); queda para la revisión final.
La prueba a mano del exe release con UAC quedó para después de la tarea 11.
Tarea 10 hecha: cambios en vivo por el USN journal en modo MFT
(`index/mft/usn.rs`: `query_journal`, `parse_usn_buffer`, `read_record`, `gather`, `watch_usn`; y
`index/reconcile.rs`: `reconcile`, el único camino para altas, bajas, renombres, tamaños y hardlinks, y
`apply_batch`). El modo lento sigue con el vigilante de carpetas (`notify`). Si se pierde el journal: pasada
completa nueva; sin journal: pasada nueva cada 10 min. En C: real (25/11): crear, crecer y borrar se ven en
~200 ms; el escaneo da 0 registros dañados después de arreglar el lector (números en `docs/es/Verification.md`).
`live_usn_read_record_on_real_records` se vuelve a correr con la suite viva después de la tarea 11.
Tarea 11 hecha (falta verificarla sobre C: real, elevada): índice guardado (`index/snapshot.rs`: `save`,
`load`, `startup_plan`; `Index::write_to`/`read_from`) en `data_dir\index\<serie-hex>.bin`, al cerrar
(`RunEvent::ExitRequested` → `shutdown`) y cada 10 min. Al abrir se carga y se muestra antes de leer el disco;
en modo MFT el journal lo pone al día desde la posición guardada (sin escanear), si no una pasada completa lo
reemplaza. Regla R6: reemplazar el índice entero sube la `epoch` del volumen; las filas viejas de `search`/`page`
vuelven `deleted` y vacías, e `index-changed` lleva `reset: true`. Sintético de 4,8 M (release): carga en
~0,6–0,7 s, guardado en ~0,2 s, archivo de 249 MB.
Tarea 14 hecha (falta la prueba elevada a mano, ver `docs/es/Verification.md`): abrir y mostrar en el
Explorador sin elevación (`shell.rs`: elevada, por el escritorio con `IShellWindows` → `IShellDispatch2::ShellExecute`;
sin admin, `ShellExecuteExW`) y papelera (`shell::recycle`: un `IFileOperation` con `RECYCLE_FLAGS`, informe por
ítem con un `IFileOperationProgressSink`). Zonas protegidas en `protected.rs` (`protected_reason` es solo texto;
`blocked_reason` además mira nombres 8.3, links de las carpetas de arriba y las carpetas de usuario).
Interfaz: `src/actions.ts` (↵ mostrar, Ctrl+↵ abrir, espacio marcar, Supr papelera), marcas por pestaña en
`store.ts` (`marks`, `currentRow`), `widgets/toast.ts` + `ToastHost.tsx`, y `askConfirm` con líneas (`sections`).
Tarea 15 hecha: pestaña Proyectos (`tabs/projects.rs`: `detect_projects`, pura sobre el `Index`, en `TabCache` por (epoch, change_count); comando `projects(letter, filter)`; `src/tabs/ProjectsTab.tsx`). Supr manda las carpetas pesadas de un proyecto (o la línea elegida) a la papelera por `recycleHeavy` → `recycleItems`, con «Se regeneran con: …».
Tarea 16 hecha: pestaña Limpieza (`tabs/cleanup.rs`: `cleanup_groups` pura sobre el `Index` + `CleanupEnv`, en `TabCache` por (epoch, change_count); comando `cleanup(letter, filter)`, el cuadro de arriba filtra con `filter_groups`; `src/tabs/CleanupTab.tsx`). Nada viene marcado; espacio marca un item o un grupo entero, Supr o el botón mandan lo marcado por `recycleItems`. En modo lento `C:\Windows\Temp` no se lee y su grupo no aparece. Ocultos y de sistema (`desktop.ini`, `Thumbs.db`) nunca se ofrecen.
Tarea 17 hecha: pestaña Apps (`tabs/apps.rs`: `read_uninstall_entries` lee solo-lectura las 3 raíces Uninstall con `winreg`; `app_rows_with` pura, tamaño = subárbol de `location` en el índice de su unidad, salvo carpetas compartidas, y si no `EstimatedSize`; comando `apps()` sin letra; `src/tabs/AppsTab.tsx`). Enter muestra la carpeta; «Desinstalar» abre Configuración › Aplicaciones (`open_apps_settings`).
Tarea 18 (fase A, borrador): scripts de versión e instalación (`scripts/release.mjs`, `scripts/install.mjs`,
`build-release.bat`) y primera versión 0.1.0. Rama de trabajo: `desarrollo-0.1` (sin remoto: commits y tags solo locales).

**Estado general: todas las pestañas hechas (Buscar, Grandes, Carpetas, Proyectos, Limpieza, Apps).** Revisión
final hecha (`.superpowers/sdd/2026-11-25-alphadisk-plan/final-review.md`) y su ola de arreglos (I1–I6 y los
menores de la regla R13). Falta la re-revisión acotada, la versión 0.1.1 y la verificación elevada (las hace el
controlador, con el aviso de Windows aceptado a mano).

Ola de arreglos (26/11), lo que cambió en el comportamiento:
- Reemplazar el índice de un volumen (R6) es por volumen de punta a punta: los comandos arman ids y filas con un
  solo read guard (`Engine::with_index_rows`), Carpetas guarda `{letter, epoch, id}` (`folderPos` en `store.ts`;
  un id de otra epoch muestra la raíz) y `index-changed {letter, reset}` solo borra las marcas de ese volumen y
  reinicia las pestañas de ese volumen (`handleReset`, `volumeReset`); Buscar se refresca en el lugar.
- Modo lento: vigía propio de `ReadDirectoryChangesW` (`index/watch.rs`, sin `notify`) que arranca **antes** del
  recorrido (lo que cambia mientras se recorre se aplica después de instalar) y avisa cuando se pierden cambios
  (búfer desbordado, `ERROR_NOTIFY_ENUM_DIR` o vigía terminado): línea `watch lost X:`, «Al día» se apaga y a los
  60 s se recorre de nuevo en segundo plano. Google Drive se recorre de nuevo cada 15 min aunque el vigía ande,
  todo el recorrido (también el pool) en prioridad baja.
- Buscar mezcla los volúmenes respetando el orden (k-way, con corte por generación) y se puede ordenar por
  coincidencia, nombre, tamaño, fecha o carpeta (texto arriba de la lista, `searchSort`).
- Memoria del modo lento (I6): el primer cambio en vivo después de una pasada duplicaba todas las columnas del
  índice (+~400 MB privados en C:); ahora crecen de a 1/64 (`room` en `index/mod.rs`). Medido en release, C: con
  3,83 M: privados 851,8 MB → 456 MB después de los primeros cambios en vivo (detalle en el informe de la ola).
- La papelera: un nombre que termina en punto o espacio se rechaza (nunca se reescribe a otro nombre); lo que
  desaparece sin que Windows diga dónde se busca en la papelera (`$I…`) y si no está va en `unconfirmed`; una
  unidad en la nube avisa en la pregunta que no tiene papelera.
- La copia elevada en release ignora `--cdp-port` y solo escribe `--bench` dentro de su carpeta de datos.
- Abrir de nuevo enfoca la ventana de un `alphadisk.exe` (no cualquier ventana titulada «AlphaDisk»).

Resultados de la verificación final de la 0.1.1 (26/11/2026, detalle en `docs/es/Verification.md`): índice de C:
por MFT 7,1 s; datos al reabrir 0,87 s; búsquedas p95 25,9 ms; cambios en vivo ~0,2 s; Drive en Buscar con «Drive».
**No cumplido:** índice 507–532 MB para 4,83 M de entradas (meta 150 MB) y app completa 810 MB privados con admin
(meta 400 MB). El diseño suponía 1–2 M de entradas; el plan para bajarlo está en «Para la 0.2».

**Interfaz (tarea 6):** estado global en `src/store.ts` (pestaña, texto del cuadro de arriba por `TabId`,
selección por lista, volúmenes y progreso). Las tareas 12–17 leen `filter(tab)` y usan `lists[tab]`.
Las pestañas con lista de archivos registran `currentRow[tab]` (la fila seleccionada) y pasan `isMarked` a
`FileList`; Limpieza (tarea 16) manda a la papelera con `recycleItems` de `actions.ts`.

## Linux (26/11/2026)

Misma app y mismo frontend; lo que habla con el sistema tiene un archivo de Windows y uno de Linux con la misma
interfaz (`#[cfg_attr(not(windows), path = "…_linux.rs")]` en `lib.rs`, `index/mod.rs`, `tabs/cleanup.rs`, `tabs/apps.rs`):
`volumes_linux.rs`, `protected_linux.rs`, `shell_linux.rs`, `single_instance_linux.rs`, `index/watch_linux.rs`,
`tabs/cleanup_linux.rs`, `tabs/apps_linux.rs`. `walk.rs` tiene un `mod sys` por sistema. La MFT y el USN
(`index/mft/live.rs`, `usn.rs` salvo `JournalState`) y los métodos del motor que los usan son solo de Windows.

- **Volúmenes = puntos de montaje** (`/`, `/boot`, `/media/usuario/USB`) de `/proc/self/mountinfo` (solo sistemas de
  archivos de disco, montados desde su raíz, fuera de `/snap` y compañía; cada dispositivo una vez). La «letra» es el
  punto de montaje (`norm_letter`: sin `/` final, sin pasar a mayúsculas); por defecto `/` y un `/home` aparte. El
  índice guardado se nombra con el UUID del sistema de archivos (`/dev/disk/by-uuid`). Sin nube.
- **Sin modo rápido ni elevación**: todo se recorre con el usuario (`pick_mode` siempre `Walk`; no hay relanzado ni
  aviso «Modo lento»). `is_elevated` solo dice si corre como root.
- **Índice con raíz Unix**: el nombre de la raíz de `/` es `""` (como `Index::new` recorta la barra) y `path(ROOT)` da
  `/`; el separador sale de la raíz (`Index::sep()`: `/` si la raíz está vacía o empieza con `/`, si no `\`). En un
  índice Unix los nombres se comparan exactos (`case_sensitive`, `name_is`, `find_path`, `Kids` y `rel_components` de
  `walk.rs`): `a` y `A` son dos archivos y una `\` es parte de un nombre. Las reglas de ubicación
  (`unix_location_category`) y las zonas de Proyectos (`unix_zone`) también se eligen por la raíz, no al compilar: los
  tests de Windows con `C:\` siguen pasando en Linux.
- **Recorrido** (`walk.rs`, `sys` de Linux): `read_dir` + `lstat` por entrada; nunca sigue links; una carpeta de otro
  dispositivo (otro disco, `/proc`, `/sys`) se lista con `REPARSE` y no se entra. El tamaño es `st_blocks × 512`
  (dispersos cuentan lo que usan) y un archivo con varios hardlinks cuenta sus bloques una sola vez (inodo). Sin
  `HIDDEN`/`SYSTEM` (los nombres con punto no son «ocultos»). Fondo: clase de E/S idle + `SCHED_BATCH` (se pueden
  deshacer sin privilegios; `nice` y `SCHED_IDLE` no).
- **Vigía** (`index/watch_linux.rs`): inotify, un watch por carpeta, **todos puestos antes de devolver** (antes del
  recorrido; en `/` con 43 k carpetas es una fracción de segundo). Carpetas nuevas reciben watch al aparecer; una
  carpeta movida pierde los suyos y recibe nuevos donde cae. `IN_Q_OVERFLOW`, la raíz que se va o el límite
  (`fs.inotify.max_user_watches`, 65.536 acá) con una carpeta nueva → `Lost`. Si el límite no alcanza al empezar,
  `watch_walk` falla y el motor recorre el volumen de nuevo cada 15 min (línea de bench `watch failed`).
- **Shell** (`shell_linux.rs`, GIO, el que ya trae WebKitGTK): abrir con `g_app_info_launch_default_for_uri`,
  mostrar con `org.freedesktop.FileManager1.ShowItems` (si no, abre la carpeta), papelera con `g_file_trash`
  (freedesktop; un disco sin papelera queda en `failed` con «Este disco no tiene papelera», nunca se borra).
  «Desinstalar» abre App Center (`snap-store`) o GNOME Software.
- **Zonas protegidas** (`protected_linux.rs`): `/` y cada punto de montaje, `/usr`, `/etc`, `/var`… (salvo lo de
  adentro de `/tmp` y `/var/tmp`), `/opt`, `/snap` y los flatpaks del usuario, la papelera (`~/.local/share/Trash`,
  `.Trash-<uid>`), `/home`, cada home, `~/.config`, `~/.cache`, `~/.local(/share)` y las carpetas XDG (ellas, no lo de
  adentro). Mira también la carpeta real de arriba si es un link.
- **Limpieza** (`cleanup_linux.rs`): `/tmp` y `/var/tmp` (> 1 día y nunca de otro usuario: `CleanupEnv::others`),
  cachés de navegadores (`~/.cache/<navegador>`, `Code Cache`/`GPUCache` del perfil, Firefox y Chromium de snap),
  cachés de herramientas, miniaturas, `/var/crash`, Descargas viejas (`XDG_DOWNLOAD_DIR`), dependencias sin uso y
  el tamaño de la papelera («Se vacía desde Archivos»). Procesos en uso por `/proc/<pid>/comm`.
- **Apps** (`apps_linux.rs`): paquetes de apt con entrada visible en el menú (de `/var/lib/dpkg/status` e
  `info/<paquete>.list`, nombre del `.desktop` en el idioma del usuario, tamaño `Installed-Size`, sin carpeta), snaps
  (`snap list`, tamaño de la imagen `.snap`, los base/core/snapd son del sistema) y flatpaks (`flatpak list`, tamaño
  declarado: sus archivos son hardlinks a un almacén compartido). `sized_by_estimate` saltea el índice para esos.
- **Una sola instancia**: `flock` en `$XDG_RUNTIME_DIR/alphadisk.lock` + socket `alphadisk.sock` por el que la
  segunda pide a la primera que venga al frente.
- **Datos**: `$XDG_DATA_HOME/AlphaDisk` (`~/.local/share/AlphaDisk`). Instalación: `./build-release.sh` →
  `~/.local/share/AlphaDisk/versiones/<v>`, entrada `~/.local/share/applications/alphadisk.desktop` y lanzador en el
  escritorio.
- **Frontend**: `src/platform.ts` (el sistema sale del user agent; en los tests Node cuenta como Windows y se cambia
  con `setOs`): `sep`, `joinPath`, `splitPath`, `pathKey`. `rowPath` de la raíz Unix es su nombre (`/`, `/home`).
  Textos: «Archivos» en vez de «el Explorador», «Tamaño que declara el paquete». Tests: `src/linux.test.ts`.
- **Medido** (26/11, build release, `/` con 316 k archivos en NVMe): índice 0,56 s, 49 MB de RSS, búsqueda p95 25 ms,
  cambio en vivo ~0,2 s, índice guardado en pantalla 36 ms. Test vivo:
  `cargo test --release --test live_linux -- --ignored --nocapture --test-threads=1`.
- **Probar el build de Windows desde Linux** (solo tipos, no linkea): `rustup target add x86_64-pc-windows-msvc` y
  `CARGO_TARGET_DIR=target/wincheck cargo check --target x86_64-pc-windows-msvc --tests`, con un `llvm-rc` de
  mentira en el PATH (un script que solo crea el archivo de `/fo`): el build script de Tauri lo pide para los recursos.

## Cómo correr

- Linux (Ubuntu 26.04, GNOME, Wayland): Rust con rustup en `~/.cargo/bin`, Node 22. Desarrollo sin
  variables especiales (`npx tauri dev`; no hay elevación). WebKitGTK no tiene CDP: `scripts/cdp.mjs` es solo de Windows.
- Rust no está en el PATH: anteponer `PATH="$HOME/.cargo/bin:$PATH"` y usar `CARGO_BUILD_JOBS=2`, siempre en primer plano.
- Tests de Rust: `cd src-tauri && cargo test`. Interfaz: `npx vitest run` y `npx tsc --noEmit`.
- Desarrollo: `ALPHADISK_NO_ELEVATE=1 npx tauri dev`. Con CDP: `... npx tauri dev -- -- --cdp-port 9333`, y
  `node scripts/cdp.mjs eval "document.title"` / `node scripts/cdp.mjs shot <png>`.
- Algo como admin: `node scripts/run-elevated.mjs <cmd> [args…]` (Windows pide permiso una vez; corre desde la
  raíz del repo con cargo en el PATH, imprime la salida y devuelve el código). `--no-elevate` primero prueba el
  envoltorio sin el aviso.
- El servidor de Vite usa el puerto fijo **1430** (`vite.config.ts` + `devUrl`), porque AlphaTerm usa el 1420.
- Para ver la primera vez (elegir discos), usar una carpeta de datos nueva: `ALPHADISK_DATA_DIR=<carpeta vacía>`.
  Nada se indexa hasta «Empezar».
- Sin `ALPHADISK_NO_ELEVATE=1` (o `--no-elevate`) la app se relanza como admin al abrir y Windows pide
  permiso; en desarrollo y tests, siempre con la variable.
- Tests vivos sobre C: (`src-tauri/tests/live_c.rs`, ignorados): compilar sin admin
  `cargo test --release --test live_c --no-run` (imprime la ruta del exe) y correr ese exe elevado:
  `node scripts/run-elevated.mjs "<exe>" --ignored --nocapture --test-threads=1`. Nunca compilar como admin.
  `known_files_setup_without_admin` prueba sin admin cómo se arman los archivos de prueba en %TEMP%.
- Tiempos: `--bench <archivo>` (o `ALPHADISK_BENCH`) agrega líneas `{event, ms, files, heapBytes, privateBytes}`
  (`privateBytes`: lo que el proceso tiene comprometido; sin pagefile es lo que se agota), por ejemplo
  `"event":"index C: mft"`. El índice guardado agrega `bytes`: `snapshot save C:`, `snapshot load C:`;
  además `usn resume C: - N changed records` (puesta al día por el journal al abrir), `snapshot rejected C: (…)` y
  `watch lost C:` (el vigía del modo lento perdió cambios).
- La copia **elevada** del build release ignora `--cdp-port` y solo acepta un `--bench` dentro de su carpeta de
  datos (M2): para medir la versión instalada elevada usar `--bench %LOCALAPPDATA%\AlphaDisk\bench.jsonl`.
  El build de desarrollo y la copia sin admin los toman como vienen.
- Medir la memoria del modo lento (procedimiento de la ola de arreglos): exe release, carpeta de datos nueva con
  `settings.json` = `{"volumes":["C:"],"firstRunDone":true}`, `ALPHADISK_NO_ELEVATE=1`, `--bench`; esperar la
  línea `index C: walk`, mirar `PrivateMemorySize64` del proceso un par de minutos (los cambios en vivo) y cerrar
  con `CloseMainWindow()` (guarda y deja la línea `snapshot save`). Cerrar siempre por PID, nunca por nombre.
- Medir carga y guardado del índice sin admin (4,8 M de entradas sintéticas):
  `cargo test --release --lib snapshot_load_4_8m -- --ignored --nocapture`.

## Versiones e instalación

- `build-release.bat` (CRLF; `.gitattributes` fuerza `*.bat eol=crlf`) o `node scripts/release.mjs [--patch|--minor|--major|--misma]`:
  sube la versión en `package.json`, `tauri.conf.json`, `Cargo.toml` y `Cargo.lock` (paquete `alphadisk`), hace el
  commit «Versión X» y el tag `vX`, compila con `npx tauri build --no-bundle` (en
  `src-tauri\target\prueba` si `target\release\alphadisk.exe` está abierto) y llama a `scripts/install.mjs`.
  Si falla la compilación o la instalación, deshace el commit y el tag. **Desde la 0.2.1 sacar versión = publicar**:
  antes de tocar nada pregunta a app-versions si se puede (`publish.mjs --preflight`: en main, al día con GitHub, tag
  libre; sin app-versions configurado no saca versión) y después de instalar sube `main` y el tag **por nombre**
  (`--no-follow-tags`) y escribe la ficha. Si solo falla publicar, la versión queda instalada y se imprime el
  comando para reintentar. `--misma` no publica.
- `scripts/install.mjs [--desde <carpeta>]` copia `alphadisk.exe` a `%LOCALAPPDATA%\AlphaDisk\versiones\<v>`
  (si esa versión está abierta, a una carpeta al lado con sello de hora), apunta y renombra el acceso directo del
  escritorio a «AlphaDisk <v>» y actualiza el anclado de la barra si existe. No borra versiones viejas. **No crea
  tarea programada** (se sacó del diseño).
- Los cambios sin commitear quedan afuera del commit de la versión pero se compilan en el exe; el script avisa.

## Actualizaciones entre PCs (app-versions, desde 0.2.1)

- Repo `github.com/missingus3r/app-versions` (clon en cada PC, `node bin/setup.mjs` una vez). `scripts/app-versions.mjs`
  es el mismo archivo que en AlphaTerm con `APP_ID = "alphadisk"`; `install.mjs` registra dónde está el código.
- Al abrir (5 s después, una vez por proceso, nunca en `tauri dev` salvo con `APP_VERSIONS_HOME`) `updates::start` corre
  `node <app-versions>/bin/check.mjs alphadisk --current <v>`. Si hay versión nueva y el código está limpio, el script
  lleva el clon al tag exacto y corre `release.mjs --misma`. La app solo lee `status/alphadisk.json`
  (`update_status`, `update_retry`, `update_open_log`) y lo muestra en `widgets/UpdateNotice.tsx`, flotando sobre la
  barra de abajo.
- **Elevada en Windows** el chequeo se lanza por el escritorio, oculto y sin admin (`shell::run_hidden_unelevated`,
  el mismo camino que abrir archivos; la línea de comandos la arma `updates::command_line`): compilar como admin
  dejaría `target` de Administradores. Sin admin, `node` directo con `CREATE_NO_WINDOW`.
- Solo se actualizan solas las versiones que ya traen el chequeo (≥ 0.2.1): la otra PC necesita un pull y un
  `release.mjs --misma` a mano una vez.

## Repo público

- GitHub: `https://github.com/missingus3r/AlphaDisk` (público, MIT). `main` arranca en un commit limpio, sin el
  historial de la 0.1: ese historial tenía capturas con archivos reales del disco del dueño. El historial completo
  queda **solo local**: la rama `desarrollo-0.1` y los tags `privado/v0.1.0` y `privado/v0.1.1`.
- **Nunca** empujar esa rama ni esos tags: nada de `git push --all` ni `git push --tags`. Se empuja `main` y cada
  tag nuevo por su nombre (`git push origin main v0.2.0`).
- Capturas del README: **solo con datos de ejemplo** (`node scripts/screenshots.mjs`: la interfaz real en el
  navegador con el IPC de Tauri simulado, `demo.html` + `src/demo/`). Nunca capturas de un disco real.
- Nada personal en el repo: las rutas de ejemplo de tests y documentos usan `C:\Users\usuario`.

## Gotchas

- **`cat` guarda dos cosas:** la categoría (bits 0–3) y el estado del nombre (bits 4–5). Se escribe siempre con
  `set_cat` y se lee con `category()`.
- **`subtree()` devuelve la vista por valor:** en bucles calientes usar `subtree_alloc` / `subtree_size`.
- **Minúsculas sin asignar memoria:** en bucles se usa `lower_eq`, `lower_starts_with`, `lower_ends_with`,
  `cmp_lower`, `lower_key8` o `fold::contains`. `name_lower` devuelve `Cow` y asigna para los nombres FOLD.
- **`alloc` va en unidades:** `Index::new` tiene unidad 1 (los tests); los índices reales usan `with_unit`. Un total
  de carpeta por categoría se satura en `u32::MAX` unidades, lo que un volumen real nunca alcanza.
- **Tests del motor:** `idle_ms` (compactación), `before_swap` (un cambio en plena compactación), `retry_missing` y
  `lose_for_test` (unidades que se van y vuelven).

- En el build de desarrollo (sin optimizar) una búsqueda amplia («a», 2,5 M de resultados) tarda ~1,8 s; las
  metas de velocidad son del build release.
- C: cambia todo el tiempo: `index-changed` llega cada 500 ms. Buscar refresca como mucho cada 1,5 s y de a
  una búsqueda por vez; si no, una búsqueda lenta nunca termina (cada refresco la cancela).
- Chromium no deja un elemento más alto que ~33,5 M px (~600 k filas): la lista usa como mucho 16 M px de
  scroll y lo reparte proporcionalmente (`MAX_SPACE` en `src/list/FileList.tsx`).
- Al probar teclas por CDP, los `KeyboardEvent` sintéticos necesitan `cancelable: true` y despacharse en
  `document.activeElement`; si no, `preventDefault` no hace nada y parece un bug.
- Los `.cmd` que escribe un script van con CRLF: con LF solo, cmd se come caracteres al principio de las líneas.
- NTFS: los fixups de un registro FILE van cada **512 bytes** aunque el sector sea de 4096 (registro de 4 KiB
  = 9 entradas). `parse_record` espera el registro tal como está en el disco (con el USN al final de cada
  tramo); el de `FSCTL_GET_NTFS_FILE_RECORD` ya viene arreglado (verificado en C: el 25/11: 65.532 de 65.532;
  `parse_record_fixed`). `read_record` igual mira con `has_raw_fixups` cómo viene y sirve en los dos casos.
- Para abrir una carpeta con `CreateFile` (por ejemplo para su número de registro) hace falta
  `FILE_FLAG_BACKUP_SEMANTICS`; `File::open` de std no lo pone y da «acceso denegado».
- NTFS: en un atributo no residente disperso o comprimido, el tamaño comprimido (en 0x40, cabecera de 0x48)
  está **solo en el tramo de VCN 0**; los tramos siguientes tienen la cabecera corta (0x40) y los runs justo
  después. Exigir 0x48 en todos daba «malformed NTFS runlist» en registros reales (38 de 8150 en C:). Un
  runlist que no se puede leer no tira el registro: queda con nombres y tamaños y `lost_runs = true`
  (`MftMeta::lost_runs`; `MftMeta::bad_in_use` cuenta los registros en uso que no se pudieron leer).
- `FSCTL_GET_NTFS_FILE_RECORD` con un registro que no está en uso devuelve el registro en uso **anterior**:
  `file_record` compara el número devuelto y da `None` si difiere.
- USN journal: una lectura que espera (`BytesToWaitFor` > 0) queda pendiente hasta que llegue un registro,
  aunque tenga `Timeout` (la documentación lo dice: el tiempo se repite). En un disco quieto no volvería nunca y
  el hilo no podría parar, así que `watch_usn` lee sin esperar (`BytesToWaitFor = 0`) y duerme 200 ms si no
  hubo nada.
- Modo MFT, después del escaneo: se releen por NTFS los registros que el escaneo no pudo leer (escritos mientras
  se leían; `MftMeta::bad_records`) y los archivos que quedaron en la raíz porque su carpeta era uno de esos
  (`bad_children`), y se repasa el último MiB del journal antes del escaneo (lo que NTFS no había escrito al
  disco todavía). Línea de bench `usn catch-up C: …`.
- `\\.\C:` solo acepta lecturas de sectores enteros (inicio y largo): `SectorReader` lee bloques de 4 MiB
  alineados en un búfer propio. Leer el volumen crudo muestra lo que NTFS ya escribió al disco, que va unos
  segundos atrás de su caché: un archivo recién creado puede no estar todavía (el test vivo reintenta).
- `$BadClus:$Bad` ocupa todo el volumen como una sola corrida dispersa y NTFS no siempre la marca dispersa:
  el lector la cuenta como 0.
- El proceso elevado no hereda el entorno: `ALPHADISK_BENCH` se pasa como `--bench`, pero
  `ALPHADISK_DATA_DIR` no llega (el elevado usa la carpeta de datos normal).
- El destructive-guard bloquea comandos de Bash que contengan la palabra «shutdown» (aunque sea código
  Rust dentro de un heredoc): editar esos archivos con Edit.
- Índice guardado: `load` verifica el checksum de todo el archivo **antes** de decodificar (dos pasadas sobre
  el archivo). Así un conteo roto nunca reserva memoria de más (sin pagefile, una reserva enorme aborta).
  Las bajas se compactan al guardar: los ids cambian solo entre una sesión y la siguiente.
- `Engine::shutdown` guarda los índices (bloquea ~0,2–0,5 s con C:); dos llamadas seguidas escriben una sola
  vez (un índice que no cambió desde que se guardó o cargó no se vuelve a escribir).
- Mientras una pasada completa reemplaza un índice que ya está en pantalla (el guardado, o el de la pasada
  anterior), el estado del volumen sigue mostrando los totales de ese índice, no el progreso de la pasada, y
  la memoria es el doble hasta que termina (los dos índices a la vez).
- `SnapshotHeader::new` toma la hora: en los tests comparar con una cabecera de `saved_at` fijo.
- Tests del motor: `hold_scans` (solo en tests) frena el escaneo después de cargar el índice guardado, para
  ver lo cargado antes de que la pasada nueva lo reemplace.
- Shell y rutas largas: `SHCreateItemFromParsingName` acepta una ruta de más de 260 caracteres pero la pasa a
  su nombre 8.3 (y con `\\?\` da `E_INVALIDARG`); `shell::shell_path` hace lo mismo antes. En un disco sin
  nombres 8.3 una ruta larga puede fallar: queda en `failed`, nunca se borra. El `$I` de la papelera guarda
  la ruta larga original.
- `#[implement]` del crate `windows` (el sink de `IFileOperation`) necesita `windows-core` como dependencia
  directa: el macro escribe rutas `windows_core::…`.
- Disco sin distinción de mayúsculas: `widgets/toast.ts` y un `Toast.tsx` serían el mismo módulo para tsc;
  por eso el componente es `ToastHost.tsx` (igual que `confirm.ts` / `ConfirmModal.tsx`).
- Los tests de `shell::` mandan a la papelera real archivos que crean en `%TEMP%` (y abren una cadena COM del
  escritorio sin lanzar nada). No abren ventanas.
- Proyectos: no se buscan marcadores dentro de carpetas pesadas, de `.git`, de `AppData` (en cualquier nivel) ni de `Windows` y `Program Files*` **en la raíz del disco** (decisión del usuario: las herramientas instaladas traen `package.json` y llenarían la lista). Una carpeta pesada dentro de esas zonas no es de ningún proyecto. `last_activity` y el total de un proyecto incluyen a los proyectos anidados. Tiempo sobre el índice real de C: (4,58 M de entradas): ~105 ms en release, ~0,8–1,3 s en el build de desarrollo; medir con `ALPHADISK_SNAPSHOT=<index\xxxx.bin> cargo test --release --lib detect_on_saved_index -- --ignored --nocapture` o con `--bench` (línea `projects C: - N projects`).
- Modo lento: el vigía arranca antes del recorrido y sus cambios esperan en el canal hasta que el índice nuevo
  está instalado (`changes_while_the_volume_is_walked_are_not_lost`). `hold_installs` (solo en tests) frena entre
  el recorrido y la instalación; `mute_watch` descarta lo que avisa el vigía (una unidad que no avisa) y
  `rescan_ms` acorta los 15 min de la nube.
- Modo lento, cambios en vivo (M3): el disco se lee **antes** del lock de escritura (`stat_all`; con una lectura
  del índice, `new_dirs`; `list_trees` para las carpetas nuevas) y el lock solo aplica lo leído. Cada carpeta que
  toca un lote se lista una vez (`Kids` en `walk.rs`): antes, 40 k archivos nuevos en una carpeta tenían el lock
  de C: tomado más de un minuto en el build de desarrollo (un recorrido de la carpeta por cada nombre) y las
  pestañas y Buscar esperaban; 20 k nombres ahora se aplican en milisegundos.
- Columnas del índice: una carga en bloque deja que los `Vec` se dupliquen; después de `finalize` (cambios en
  vivo) crecen de a 1/64 (`room`). Duplicar ~450 MB de columnas por un archivo nuevo comprometía otro tanto.
- Mayúsculas Unicode (M20): `to_lowercase` no es la tabla de mayúsculas de NTFS. `İstanbul.txt` queda
  `i̇stanbul.txt` (con un punto combinante) y `istanbul` no lo encuentra. Bajo impacto; no se arregló.
- **Solid 2.0: lo que se escribe se ve en el próximo flush.** `setX(v); x()` todavía devuelve el valor viejo: el
  que lee justo después de escribir usa una variable propia (`totalNow`, `built` en Grandes, el bloque bajo el
  mouse en el Mapa) o un setter con función (`setX((prev) => …)`, que encadena sobre lo pendiente: las marcas de
  `store.ts`). En los tests, `flush()` después de escribir. `listState().count` es un número común porque solo lo
  lee el teclado.
- **Efectos de Solid 2.0:** `createEffect(compute, apply)`. Para «cuando cambia esto, hacé aquello» está
  `onChange(deps, fn)` en `src/reactive.ts` (como el `on()` de 1.x: solo sigue `deps`, lo que `fn` lee no cuenta).
  La segunda función de un efecto solo puede devolver `undefined` o una función de limpieza: otra cosa (una
  promesa, un booleano) frena toda la reactividad de la app. Estado que sale de otro se deriva (`settled` de
  Buscar), no se escribe desde un efecto. Listas que llegan como objetos nuevos en cada carga (Apps, migas, cambios
  del aviso) van con `<For keyed={false}>`. `onMount` pasó a ser `onSettled` (la limpieza se devuelve). Los tests
  corren con el build de navegador de Solid: no poner `environment: "node"` en `vitest.config.ts`.

## Reglas del motor (no romper)

- **Locks de los índices.** Solo `Engine::with_index_rows` arma filas para ids, y con el mismo read guard con que
  se encontraron los ids (el closure `rows` no toma locks: nunca llamar `with_index*` adentro, dos lecturas
  anidadas del mismo `RwLock` se traban si hay un escritor esperando). Varios locks de volúmenes a la vez solo
  para leer y en orden ascendente de slot (`active_vols` ya viene así); hoy solo `Engine::search` lo hace.
  Ningún escritor toma el lock de un índice mientras espera el de otro.
- **`snapshot::VERSION` (M16).** La categoría de cada entrada se guarda en el índice y se reusa al cargar: si
  cambian las reglas de `categories.rs` (o el formato de `Index::write_to`), subir `snapshot::VERSION`; si no,
  las categorías viejas siguen hasta la próxima pasada completa (en modo MFT con journal, nunca).

## Decisiones tomadas (del registro del plan, R1–R12)

- R1: la raíz de un volumen se llama como su ruta real sin barra final («C:»), así `path()` da rutas que sirven para abrir y la papelera.
- R2: el índice guardado incluye el mapa registro→entradas; sin él el USN no encuentra entradas.
- R3: los tests de `parse` pasan un `Clock` fijo.
- R4: `Index::change_count()` invalida las cachés de Grandes, Tipos, Proyectos y Limpieza, con hasta
  `tabs::MAX_AGE` (5 s) de atraso mientras solo llegan cambios en vivo (M14; otra epoch las invalida siempre).
  Las edades de Limpieza se calculan con los grupos (`CleanupGroup::ages`), no en cada pedido.
- R5: Vite en el puerto fijo 1430 (AlphaTerm usa el 1420).
- R6: reemplazar un índice entero sube la `epoch` del volumen; las filas viejas salen `deleted` y `index-changed` lleva `reset: true`.
- R7: `FSCTL_GET_NTFS_FILE_RECORD` devuelve el registro con los fixups ya aplicados (`parse_record_fixed`).
- R8: `$MFT` puede tener `$ATTRIBUTE_LIST`; el lector junta los extents de los registros de extensión.
- R9 (usuario): sin imagen NTFS de prueba ni discos virtuales; el lector se verifica solo sobre el C: real, elevado y de solo lectura.
- R10/R11: la prueba manual de la app (aviso al abrir, modo rápido, «Al día», reabrir, cancelar → modo lento, «Abrir como admin») va una sola vez en la verificación final, sobre la versión instalada.
- R12: la tarea 18 va en dos fases: scripts, release y mediciones sin admin; después revisión de toda la rama; la verificación elevada se hace una sola vez sobre la última versión instalada.
- Sin revisión por tarea: una sola revisión completa al final.
- Límites aceptados (revisión final, `final-review.md`): modo lento sin hardlinks (cuentan doble); agrupar en
  Grandes sobre los 1.000 más grandes y Carpetas con tope de 5.000 hijos (los dos dicen «Los N más grandes…»);
  sin fsync antes del rename del índice guardado (uno roto falla el checksum y cuesta una pasada); la memoria del
  índice (~105–119 B por entrada) no llega a la meta en este C: de 3,8–4,8 M entradas (R14: se re-fija con el usuario).
  Ya **no** son límites (arreglados en la ola): el multi-volumen de Buscar con C: primero y lo que cambia durante
  la pasada del modo lento.
- R13–R15 (ola de arreglos): I1–I6 + M1, M2, M6–M11, M15, M19 y estas notas, y también M3 y M14; el
  rediseño de la memoria del índice y la CSP (M17) no entran en la 0.1.x.

## Hecho en la 0.2

Diseño `docs/es/specs/2026-11-26-alphadisk-0.2-design.md`, plan `…-0.2-plan.md`. En C: real (26/11/2026), el índice
pasó de 109 B a **68,9 B por entrada (312 MB)**, y las búsquedas quedaron iguales o más rápidas (`e` 321 → 162 ms,
`system32\drivers` 227 → 47 ms). Los números están en `docs/es/Verification.md`.

- A: `mtime` u32 (fuera de 1970–2106 se satura) y `alloc` u32 en unidades del volumen (`Index::with_unit`; el
  clúster, o 4 KiB en la nube con `volumes::alloc_unit`). `snapshot::VERSION` = 2: el índice de la 0.1 se descarta.
- C: `csr_start` por ordinal de carpeta.
- D: `Totals` empaquetado de 52 B (sin `alloc`: es la suma de `by_cat`), con `DirTotals` como vista en bytes.
- B + E: estado del nombre en los bits altos de `cat` (SAME, FOLD, COPY, COPY_LEN). Solo los nombres no ASCII que
  cambian guardan copia. La búsqueda compara sin pasar a minúsculas (`index/fold.rs`, SSE2).
- F: `DirRank`, el rango sobre un vector de bits, reemplaza `dir_ord`.
- G: `size` u32 con `big` para los archivos de 4 GiB o más.
- La búsqueda lee directo los totales de carpeta (`subtree_alloc`, `subtree_size`) y desempata por `lower_key8`.
- M4: compactación con la ventana 2 minutos sin foco y nada marcado (`compact_if_idle`, `Index::compacted`).
- M5: `GetCompressedFileSizeW` en modo lento para archivos dispersos, comprimidos y de la nube (nunca los
  `RECALL_ON_OPEN`).
- M12: una unidad elegida que falta se vuelve a mirar cada 60 s (`retry_missing`).
- M13: términos con `\` sin armar rutas (`Resolved`); el código de la 0.1 queda como oráculo de los tests.
- M18: test de memoria realista (`realistic_index`, tope 70 B) y test vivo con las metas
  (`live_c_index_bytes_and_search_p95`).

## Para después

- Índice guardado mapeado en memoria (solo lectura) más un delta en RAM, si hiciera falta bajar más.
- M17: CSP en `tauri.conf.json` (`default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:`),
  probando que no rompa el IPC de Tauri.
- Vigilante de rutas (de la revisión de la 0.1):
  - la cola de cambios no tiene tope durante un recorrido largo;
  - no hay espera creciente si se pierden cambios una y otra vez;
  - las escrituras en vivo de G: corren con prioridad de fondo;
  - tras perder el vigilante, el encabezado dice «Indexado, sin cambios en vivo» aunque los cambios se apliquen.
- `remove` deja en `big` la línea de un archivo muerto (pocos bytes; el índice guardado no la lleva).
- La búsqueda «e» (3 M de resultados) sigue por encima de los 50 ms del diseño original (162 ms).
- Pie y Novedades (como en AlphaTerm): `src/ShortcutBar.tsx` muestra a la derecha la versión (`app_info` en Rust con commit `+` si había cambios sin commitear, fecha y ruta del exe desde `src-tauri/build.rs`) y el botón `✦ Novedades` (`src/widgets/ChangelogModal.tsx`, `src/widgets/changelog.ts`). `scripts/changelog.mjs` (lógica en `scripts/changelog-lib.mjs`, tests en `scripts/changelog.test.mjs`) genera `src/generated/changelog.json` (en `.gitignore`) desde los tags `vX.Y.Z` al correr `dev`, `build`, `typecheck` y `test`. Los textos de la interfaz pasan por `t()`; la traducción de commits a `en`/`pt` (`src/i18n/changelog/<lang>.json` + `--faltan`) queda pendiente para cuando se agreguen las traducciones de la app.

## Global Constraints

**Identidad:** nombre `AlphaDisk`; exe `alphadisk.exe`; crate `alphadisk`, lib `alphadisk_lib`; identificador `uy.alphadisk.app`.

**Datos:** Linux: `~/.local/share/AlphaDisk/` (mismo contenido, sin `webview-admin`). Windows: `%LOCALAPPDATA%\AlphaDisk\` (`settings.json`, `index\<serie-hex>.bin`, `webview\`, `webview-admin\`);
`ALPHADISK_DATA_DIR` la reemplaza (pruebas). Instalación en `%LOCALAPPDATA%\AlphaDisk\versiones\<v>`. Sin tarea programada.

**Elevación y disco:** manifiesto `asInvoker`; al abrir sin elevación la app se relanza con `runas`.
`ALPHADISK_NO_ELEVATE=1` o `--no-elevate` lo evitan (usarlo siempre en desarrollo y tests). El entorno no pasa al
proceso elevado: todo va por argumentos (`--cdp-port N`, `--bench <archivo>`, `--replace`); en release la copia
elevada ignora `--cdp-port` y solo escribe el bench dentro de su carpeta de datos. El disco se abre solo
para lectura; lo único que modifica archivos del usuario es la papelera.

**Papelera (Linux):** `g_file_trash` de GIO; lo que no puede ir a la papelera queda donde está, con el motivo.
**Papelera:** `IFileOperation` con `FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING`.
Nunca borrar para siempre, vaciar la papelera ni ejecutar desinstaladores. Abrir archivos y mostrarlos en el
Explorador siempre sin elevación (`IShellDispatch2::ShellExecute`); si falla, avisar, nunca caer a un `ShellExecute` elevado.

**Rendimiento:** índice de C por MFT < 15 s; datos en pantalla con índice guardado < 2 s; búsqueda p95 < 50 ms con
1,5 M de entradas; cambio en disco visible < 2 s; índice < 150 MB por 1,5 M de entradas; app completa < 400 MB.

**Tiempos:** `index-progress` máx. 10/s por volumen; `index-changed` máx. cada 500 ms; páginas de 200 filas; índice
guardado al cerrar y cada 10 min; sin USN journal, reindexado cada 10 min; Google Drive: nueva pasada cada 15 min si fallan los cambios en vivo.

**Interfaz:** grilla de 7 filas y 40 a 70 columnas según el ancho; umbrales de Limpieza: temporales > 1 día,
Descargas >= 90 días, dependencias >= 60 días; tamaños en base 1024 con «KB/MB/GB/TB» y números en `es-UY`
(«54,6 GB», «896.109»). Estilo flat 2.0: sin cajas ni bordes, colores planos, sombra suave solo en lo que flota,
búsqueda sin contorno, pestañas como texto, botones planos; la grilla es lo más colorido. En tareas de interfaz
cargar la skill `frontend-design:frontend-design`. Textos visibles en español dentro de `t()`/`k()`; comentarios
y nombres de archivo en inglés. Nunca `window.confirm` (usar `askConfirm`), nunca atajos con Ctrl+Alt.

**Ids estables:** los ids de entrada no se reutilizan mientras la app está abierta; las bajas se compactan solo al cargar un índice guardado.

**Commits:** asunto corto en español; autor `missingus3r` (noreply, ya configurado); cierre con
`Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` y `Claude-Session: ...`.
