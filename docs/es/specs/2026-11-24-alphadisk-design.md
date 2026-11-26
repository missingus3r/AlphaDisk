# AlphaDisk — diseño (24/11/2026)

> Nombre de trabajo: **AlphaDisk** (pendiente de confirmar). Carpeta: `Desktop\AlphaDisk`.

## 1. Qué es y por qué

Una app de escritorio para Windows que junta dos herramientas que el usuario usa por separado:

- **Everything:** encontrar cualquier archivo del disco al instante, mientras se escribe.
- **WizTree:** ver qué ocupa lugar en el disco y hacer espacio.

La quiere para las dos cosas por igual, más que nada para **que sea rápida**: la interfaz nunca
espera. Puede seguir indexando en segundo plano, pero lo que ya se sabe se muestra y se puede buscar.

La interfaz copia la captura `Desktop\2026-11-23 15_09_28-Greenshot.png`:

- pestañas arriba y espacio libre a la derecha;
- un título grande con el total;
- una **grilla de cuadraditos** que se va pintando de colores mientras analiza, donde cada color es la
  suma de un tipo de archivo;
- una leyenda con el total de cada tipo;
- la lista de archivos con su etiqueta de tipo, carpeta, fecha, tamaño y una barra fina proporcional;
- una barra de atajos abajo.

## 2. Metas, no-metas, anti-metas

**Metas**
- Primer indexado completo de C: (930 GB, ~1–2 M de archivos) en menos de 15 s en modo rápido.
- Con el índice guardado, datos en pantalla en menos de 2 s desde que se abre (el piso es WebView2, ~1,2 s).
- Búsqueda: menos de 50 ms por tecla (p95) sobre todo el disco; lista de resultados fluida a 60 fps.
- Cambios en el disco (crear, borrar, mover, crecer) visibles en menos de 2 s.
- Índice en memoria de menos de 150 MB para 1,5 M de entradas; app completa de menos de 400 MB.
- Hacer espacio: ver qué pesa y mandarlo a la papelera de Windows sin salir de la app.

**No-metas (primera versión)**
- Buscar texto dentro de los archivos.
- Discos de red; modo rápido en volúmenes que no sean NTFS (los FAT/exFAT van por el modo lento).
- Buscador de duplicados.
- Borrar sin pasar por la papelera, o vaciar la papelera.
- Apps de la Microsoft Store (solo programas Win32 del registro).
- Servicio de Windows que indexe con la app cerrada (enfoque B, quizás más adelante).
- Inglés y portugués (los textos quedan preparados con `t()`, como en AlphaTerm).
- Limpieza programada o automática.

**Anti-metas (si pasa esto, fracasó aunque funcione)**
- Que la interfaz se trabe o tironee mientras indexa, o que escribir en el buscador tenga demora.
- Borrar algo sin confirmación explícita, o que no se pueda recuperar de la papelera.
- Que Limpieza proponga archivos del sistema (nada bajo `C:\Windows` salvo `C:\Windows\Temp`).
- Abrir archivos o programas **como administrador** sin querer (ver 5.2).
- Usar tanta memoria que fallen otros programas: el pagefile está apagado y el límite de commit es la RAM (31 GB).

## 3. Restricciones

- Windows 11 Pro, un solo disco: C:, NTFS, 930 GB (77 GB libres al 24/11/2026).
- La cuenta del usuario es administradora con UAC activo (token filtrado, `ConsentPromptBehaviorAdmin = 5`).
- Mismo stack que AlphaTerm: Tauri 2 + Rust, Vite + TypeScript + SolidJS 1.9.
- Rust 1.99.1 está fuera del PATH: anteponer `~/.cargo/bin` en cada comando.
- Con poca RAM libre, Claude Code mata los builds en segundo plano: compilar en primer plano con
  `CARGO_BUILD_JOBS=2`.
- El disco se abre **solo para lectura**. Lo único que escribe la app sobre archivos del usuario es
  mandarlos a la papelera.
- Commits con el mail noreply de GitHub (`17792815+missingus3r@users.noreply.github.com`), configurado en
  el repo. Nunca con el de Hotmail.

## 4. Enfoques considerados

| | Cómo indexa | A favor | En contra |
|---|---|---|---|
| **A** | Lee directo la MFT de NTFS y sigue los cambios por el USN journal. Se abre como admin (aviso de Windows al abrir). | Segundos para todo el disco; ve todo, incluso `System Volume Information`; al reabrir solo pone al día lo que cambió. | Corre como admin: hay que cuidar no abrir cosas como admin, y arrastrar al Explorador no anda. |
| **B** | Un servicio de Windows elevado que indexa, y la app normal le pregunta por un named pipe. | Índice siempre al día, incluso con la app cerrada; la ventana corre sin admin. | Un servicio corriendo siempre; mucho más código. |
| **C** | Sin admin: recorre carpetas en paralelo y vigila cambios con `ReadDirectoryChangesW`. | Simple, sin permisos. | La primera pasada por C: tarda minutos; los cambios con la app cerrada solo se ven en la próxima pasada. |

**Elegido por el usuario: A, y si no hay admin, C.** B queda para el futuro si hace falta el índice vivo
siempre.

## 5. Arquitectura

### 5.1 Procesos y arranque elevado

- Un solo ejecutable `alphadisk.exe`. **Sin tarea programada** (decisión del usuario): la idea es abrirlo
  como admin y elegir el disco.
- **Al abrir sin elevación:** se relanza a sí mismo con `ShellExecuteExW` y el verbo `runas`, lo que
  muestra el aviso de Windows (UAC).
  - Si el usuario acepta, la instancia sin elevación se cierra y sigue la elevada.
  - Si cancela, sigue sin admin en **modo lento (C)**, con un aviso discreto: «Modo lento (sin admin) ·
    Abrir como admin».
  - El manifiesto queda en `asInvoker` para que exista esa salida. Con `requireAdministrator`, cancelar
    el aviso no abriría nada.
- **Al abrir elevado** (por ejemplo, con «Ejecutar como administrador»): modo rápido (A) directamente.
- **Elegir disco:**
  - La primera vez, una pantalla lista los volúmenes con letra, tipo, tamaño y libre, con C: preseleccionado.
  - Se indexa solo lo elegido. La elección se recuerda y se cambia desde el selector del encabezado.
  - Google Drive (`G:`, FAT32 «Google Drive», que Windows muestra como disco fijo) aparece como «nube ·
    solo búsqueda» y **viene elegido** (decisión del usuario):
    - sus archivos salen en Buscar, con una etiqueta «Drive»;
    - no suman al espacio ocupado ni a la grilla, porque no viven en C:;
    - no tiene pestañas de espacio (Grandes, Carpetas, Tipos, Limpieza).
- Una sola instancia: si ya hay una abierta, se la trae al frente.

### 5.2 Trampas de correr como admin (obligatorio resolver)

- **Abrir un archivo o «Mostrar en el Explorador»** desde un proceso elevado abre el programa elevado.
  Hay que lanzarlo **sin elevación**, pidiéndoselo al shell del escritorio: `IShellWindows` →
  `IShellDispatch2::ShellExecute`, el método documentado por Raymond Chen. Si falla, no abrir y avisar.
  Nunca caer a un `ShellExecute` elevado.
- Arrastrar desde la app a otros programas no anda entre niveles de integridad. No es parte de la
  primera versión.
- WebView2 corre como el mismo usuario (token elevado de la misma cuenta): carpeta de datos en
  `%LOCALAPPDATA%\AlphaDisk\webview`.

### 5.3 Motor de índice (Rust, `src-tauri/src/index/`)

Interfaz común, dos fuentes:

**Fuente MFT (modo rápido)**
1. Abre `\\.\C:` de solo lectura (con permisos de compartir lectura y escritura).
   `FSCTL_GET_NTFS_VOLUME_DATA` da el inicio de la MFT, el tamaño de registro y el tamaño de clúster.
2. Lee el registro 0 (`$MFT`), toma de su `$DATA` la lista de extents (la MFT puede estar fragmentada) y
   lee esos extents en bloques grandes (~4 MB), en orden.
3. Por cada bloque, en paralelo (rayon):
   - aplica los fixups del update sequence;
   - descarta los registros que no están en uso;
   - parsea `$STANDARD_INFORMATION` (fechas, atributos), `$FILE_NAME` (padre y nombre; se ignora el
     espacio de nombres DOS 8.3) y el `$DATA` sin nombre (tamaño real y asignado, residente o no).
4. Registros de extensión (con base reference): sus atributos se suman al registro base. `$ATTRIBUTE_LIST`
   se resuelve por esa vía.
5. Hardlinks: cada nombre Win32 es una entrada que se puede buscar, pero el tamaño suma **una sola vez**
   en los totales (en el primer padre).
6. Mientras se lee, se van sumando los totales por categoría según la extensión. Eso **anima la grilla**
   desde el primer segundo, aunque todavía no se puedan armar las rutas.
7. Al terminar la pasada se arma el árbol, se calculan los tamaños de cada carpeta de abajo hacia
   arriba, se reclasifica por ubicación (ver 5.6) y se habilita la búsqueda.

**Cambios en vivo (USN journal)**
- `FSCTL_QUERY_USN_JOURNAL` → `JournalID` y `NextUsn`. Si el journal no está activo, **no se crea**:
  se reindexa cada 10 min con la app abierta.
- Hilo que lee con `FSCTL_READ_USN_JOURNAL` y espera bloqueado a que haya cambios. Procesa los
  registros con `USN_REASON_CLOSE` (el cambio ya terminado) agrupados.
- Altas, bajas y renombres se aplican directo. Cuando cambia un tamaño, se vuelve a leer el registro con
  `FSCTL_GET_NTFS_FILE_RECORD` (mismo parser, sin abrir el archivo) y la diferencia se propaga por la
  cadena de padres.
- Avisa a la interfaz como mucho cada 500 ms.

**Fuente de recorrido (modo lento)**
- Recorrido paralelo con `FindFirstFileExW(FindExInfoBasic, FIND_FIRST_EX_LARGE_FETCH)` en un pool que se
  reparte el trabajo. El tamaño asignado se estima redondeando al clúster.
- **No sigue reparse points** (junctions, symlinks), así no hay bucles ni doble conteo. Las carpetas sin
  acceso se cuentan como «sin acceso».
- Cambios en vivo con `ReadDirectoryChangesW` recursivo sobre la raíz (crate `notify`, como AlphaTerm).
  Si se desborda, se vuelve a recorrer esa rama.

**Estructura en memoria (struct-of-arrays, índice `u32` por entrada)**
- Por entrada: `parent`, `name_off`/`name_len` sobre un arena de nombres, `size`, `alloc`, `mtime`,
  `flags` (carpeta, oculto, sistema, reparse, borrado), `cat` (u8), `ext_id` (u16).
- En modo MFT, de número de registro a entrada se pasa por un `Vec<u32>` indexado por el número de
  registro (es denso).
- Por carpeta: tamaño del subárbol, cantidad de archivos y **totales por categoría**. Así la grilla de
  cualquier carpeta sale al instante; con ~200 k carpetas × 12 categorías son ~20 MB.
- Las bajas se marcan como borradas y se compactan al guardar.
- Detalle de layout (UTF-8 o UTF-16, copia en minúsculas o pliegue al vuelo) a criterio del constructor,
  dentro de la meta de memoria.

**Índice guardado**
- `%LOCALAPPDATA%\AlphaDisk\index\<serie-del-volumen>.bin`. Cabecera: versión del formato, serie del
  volumen, modo (mft/recorrido), `JournalID`, `NextUsn` y fecha. Después van los arreglos.
- Se escribe al cerrar y cada 10 min, de forma atómica (temporal + rename).
- Al abrir: se carga, se muestra al instante y se pone al día.
  - En modo MFT: con el journal desde `NextUsn`. Si cambió el `JournalID` o el journal se dio vuelta,
    reindexa completo.
  - En modo lento: se muestra marcado «puede estar desactualizado» mientras se vuelve a recorrer.

**Volúmenes:**
- Se indexan solo los que eligió el usuario (5.1); por defecto, C:. NTFS con admin va por MFT; el resto, por
  recorrido.
- Si hay más de uno elegido, Buscar busca en todos y cada volumen tiene su índice guardado.
- Los totales y la grilla son siempre del volumen que muestra el encabezado. Nunca se suman entre
  volúmenes, así el espacio libre de C: no se cuenta dos veces.
- **Google Drive (solo búsqueda):**
  - Se indexa por recorrido, que solo lee la lista de archivos y no baja nada de la nube.
  - Corre con prioridad baja, después de C:, y nunca frena al indexado de C:.
  - Si `ReadDirectoryChangesW` no informa bien los cambios en esa unidad, se vuelve a recorrer cada 15 min.
  - Si Drive no está abierto (no hay `G:`), sus resultados no aparecen y no da error.

### 5.4 Búsqueda

**Sintaxis** (palabras clave en español):
- Términos sueltos = Y, sin distinguir mayúsculas, como subcadena del nombre. Si el término tiene `\`,
  compara contra la ruta.
- `"frase exacta"`, comodines `*` y `?`, y `-palabra` para excluir.
- `ext:mp4;mkv`, `tipo:video`, `>1gb`, `<10mb`, `tamaño:1gb..5gb`.
- `en:Desktop` o `en:"C:\Users\usuario\Desktop"` (dentro de esa carpeta, por ancestros).
- `fecha:hoy|semana|mes|año`, `>2026-01-01`.
- `carpeta:` y `archivo:` para mostrar solo carpetas o solo archivos.

**Ejecución**
- Recorre en paralelo todas las entradas, con los filtros baratos primero (tamaño, extensión,
  categoría) y después el nombre (`memchr::memmem`).
- Cada tecla sube un número de generación y la búsqueda anterior se corta sola.
- Orden por defecto: calidad de coincidencia (nombre exacto > prefijo > contiene), después tamaño. Se
  cambia a nombre, tamaño, fecha o carpeta.
- El backend guarda la lista de ids del resultado. La interfaz pide páginas de 200 por desplazamiento,
  con lista virtualizada.
- La ruta se arma subiendo por los padres, solo para las filas visibles.

### 5.5 Comunicación con la interfaz

- Comandos de Tauri: `search`, `page`, `tab_data(tab, filtro, orden)`, `folder(id)`, `open`,
  `reveal`, `recycle(ids)`, `volumes`, `elevate`.
- Eventos:
  - `index-progress`: hasta 10 por segundo, con archivos vistos, bytes, totales por categoría y fase.
  - `index-changed`: el índice cambió, refrescar la vista actual.
- JSON alcanza para páginas de 200. Si se queda corto, `tauri::ipc::Channel` binario (como la PTY de
  AlphaTerm).

### 5.6 Categorías

**Clasificación en dos pasos**
1. Al leer, por extensión.
2. Con el árbol armado, una pasada de arriba hacia abajo aplica el contexto de la ubicación, en este
   orden de prioridad:

| Categoría | Regla | Color (de la captura) |
|---|---|---|
| Sistema | `C:\Windows`, `hiberfil.sys`, `pagefile.sys`, `swapfile.sys`, `System Volume Information`, `$Recycle.Bin`, metadatos `$…` de NTFS | gris oscuro |
| Modelos IA | `.gguf .safetensors .ckpt .pt .pth .onnx .tflite .mlmodel`, y todo bajo `.ollama\models`, `huggingface\hub`, `lm-studio\models` | naranja |
| Desarrollo | código fuente, y todo dentro de `.git`, `node_modules`, `target`, `.venv`/`venv`, `__pycache__` y similares (ver 5.7) | verde |
| Apps | `Program Files`, `Program Files (x86)`, `WindowsApps`; `.exe .dll .msi .msix` en otros lados | celeste |
| Datos de apps | `AppData`, `ProgramData` (lo que no ganó una categoría anterior) | violeta azulado |
| Video y audio | extensiones de video y audio | violeta |
| Imágenes | extensiones de imagen, RAW, PSD | rosa |
| Documentos | PDF, Office, texto, libros | amarillo |
| Comprimidos | `.zip .7z .rar .iso .tar .gz` … | turquesa |
| Otros | lo demás | gris |

Más dos estados de la grilla: **Analizando** (gris claro animado) y **Libre** (gris muy oscuro).

Las listas exactas de extensiones las arma el constructor, en `categories.rs`, con tests.

### 5.7 Pestañas

El cuadro de búsqueda de arriba cambia según la pestaña:
- en **Buscar** busca en todo el disco;
- en las otras filtra la lista de esa pestaña, con la misma sintaxis.

Cada pestaña:

1. **Buscar.** Resultados de todos los volúmenes mientras se escribe.
2. **Grandes.** La captura: los archivos más pesados por tamaño asignado, con su etiqueta de tipo.
3. **Carpetas.** Como WizTree:
   - lista de hijos ordenada por tamaño del subárbol, con migas de pan;
   - ↵ entra a la carpeta y Retroceso sube;
   - la grilla y la leyenda muestran **la carpeta actual** (sin «Libre»).
4. **Tipos.** Total por categoría y, adentro, por extensión. Elegir una extensión lleva a Buscar con
   `ext:x`.
5. **Proyectos.**
   - Un proyecto es una carpeta con `.git`, `package.json`, `Cargo.toml`, `pyproject.toml`,
     `requirements.txt`, `go.mod`, `*.sln`/`*.csproj`, `pom.xml` o `build.gradle`. **Gana la más
     interna:** cada carpeta con marcador es su propio proyecto, y cada carpeta pesada pertenece al
     proyecto más cercano hacia arriba. Un `.git` cuenta solo si es válido (tiene `HEAD`). Así el `.git`
     del Escritorio no se traga a AlphaTerm ni a `AI PROJECTS`.
   - Por proyecto: tamaño total, **peso de dependencias y builds** (`node_modules`, `target`, `.venv`/`venv`
     con `pyvenv.cfg`, `__pycache__`, `.next`, `.nuxt`, `.gradle`, `.turbo`, `.parcel-cache`,
     `.pytest_cache`, y `dist`/`build` solo si hay un `package.json` al lado) y última actividad (archivo
     más nuevo, sin contar esas carpetas ni `.git`).
   - Acción: mandar las dependencias a la papelera, con una confirmación que dice cómo se regeneran
     (`npm install`, `cargo build`…).
6. **Limpieza.** Grupos de candidatos, cada uno con su total. Nada viene marcado; el usuario marca.
   - Temporales del usuario (`%TEMP%`, más de 1 día) y de Windows (`C:\Windows\Temp`).
   - Cachés de navegadores (Chrome, Edge, Opera, Firefox: `Cache_Data`, `Code Cache`, `GPUCache`). Si el
     navegador está abierto, se avisa.
   - Cachés de herramientas: `npm-cache`, `pip\Cache`, yarn, `~\.cargo\registry\cache`, caché http de
     NuGet.
   - Volcados de errores (`%LOCALAPPDATA%\CrashDumps`, `ProgramData\Microsoft\Windows\WER`).
   - Descargas sin tocar hace 90 días o más.
   - Dependencias de proyectos sin actividad hace 60 días o más.
   - Papelera: **solo muestra cuánto ocupa**, con un botón para abrirla. No se vacía desde la app.
7. **Apps.** Programas Win32 de las claves `Uninstall` (HKLM 64 y 32 bits, HKCU).
   - Tamaño = subárbol de `InstallLocation` según el índice. Si no se puede, `EstimatedSize`.
   - Acciones: abrir la carpeta y «Desinstalar», que abre `ms-settings:appsfeatures`. No se ejecutan
     desinstaladores desde la app.

### 5.8 Interfaz

- Ventana sin marco, tema oscuro como la captura. Las pestañas van en la barra de título, con
  minimizar, maximizar y cerrar de Windows a la derecha. El espacio libre y el selector de volumen van a
  la derecha de las pestañas.
- **Encabezado:** el título de la pestaña («Archivos grandes»…), el total grande (uso del volumen, o de
  la carpeta en Carpetas) y la línea de estado: «Analizando… 896.109 archivos · 270 GB», o «Al día» con
  un punto verde.
- **Grilla:**
  - 7 filas; las columnas dependen del ancho (~40 a 70). Cada celda vale capacidad / celdas.
  - Orden: categorías de mayor a menor, Otros, Analizando y Libre. «Analizando» es lo usado del volumen
    que todavía no se indexó.
  - Al llegar datos, las celdas grises cambian a su color con una transición corta, y las de
    «Analizando» tienen un brillo que se mueve.
  - Pasar el mouse da categoría y tamaño. Clic en la leyenda o en una celda filtra la lista por esa
    categoría.
  - Implementación: grilla CSS con un div por celda (~400) o canvas, a criterio del constructor.
- **Lista:** icono por categoría, nombre, etiqueta de tipo con su color, ruta abreviada (`~` = carpeta
  del usuario), fecha relativa, tamaño y la barra fina proporcional al mayor de la lista, del color de
  su categoría. Virtualizada.
- **Atajos** (barra de abajo; `?` abre la lista completa):
  - Con el foco en el cuadro de búsqueda, las letras escriben, ↑↓ mueven la selección y ↵ actúa.
  - Con el foco en la lista: ↑↓ mover, ↵ mostrar en el Explorador, Ctrl+↵ abrir, espacio marcar, Supr
    papelera, `/` filtrar, `c` agrupar (por categoría o carpeta), `?` atajos, 1–7 pestañas, Esc limpiar.
  - Cualquier otra letra con el foco en la lista lleva a Buscar con esa letra («empezar a escribir desde
    cualquier lado»).
  - Ctrl+F y Ctrl+K siempre van al buscador. Nunca atajos con Ctrl+Alt (AltGr).
- **Papelera:**
  - Confirmación dentro de la app (como `askConfirm` de AlphaTerm, nunca `window.confirm`), con cantidad
    y tamaño total.
  - Después, `IFileOperation` con `FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION |
    FOF_WANTNUKEWARNING`. Esta última hace que, si algo no entra en la papelera, **Windows pregunte**
    antes de borrarlo para siempre.
  - Los errores (archivo en uso, sin permiso) se listan al final.
  - **Zonas protegidas:** como en modo rápido la app es admin, nunca manda a la papelera nada bajo:
    - `C:\Windows` (salvo `C:\Windows\Temp`);
    - `Program Files`, `Program Files (x86)` y `WindowsApps` (para eso está «Desinstalar»);
    - `ProgramData\Microsoft` (salvo WER);
    - `System Volume Information` y `$Recycle.Bin`;
    - los metadatos `$…` y los archivos de sistema de la raíz (`hiberfil.sys`, `pagefile.sys`, `swapfile.sys`).

    Esos archivos se ven y se buscan, pero Supr dice por qué no se puede. La lista vive en un solo módulo
    con tests.

## 6. Pruebas

- **Rust, unitarias:**
  - parser de registros MFT con registros armados a mano: fixups, residente y no residente, runlists,
    registro de extensión, hardlinks, registros fuera de uso;
  - parser de consultas;
  - búsqueda sobre un índice sintético;
  - propagación incremental de tamaños y totales por categoría;
  - clasificador de categorías, detección de proyectos y reglas de limpieza sobre árboles sintéticos.
- **Imagen NTFS de prueba:**
  - Un `.vhd` chico con archivos conocidos (carpetas anidadas, hardlinks, archivos grandes, residentes y
    fragmentados, MFT con registros de extensión), creado **una vez** con el OK del usuario, porque crearlo
    pide admin.
  - El lector de la MFT lee de cualquier fuente que se pueda leer y posicionar, así que los tests leen la
    imagen como archivo, **sin admin**.
  - El USN journal no se puede probar así.
- **Rust, integración (ignorados por defecto, necesitan admin):** en momentos clave del plan se corren
  elevados y el usuario acepta el aviso de Windows.
  - indexar C: real y comparar el total con lo usado del volumen (diferencia menor al 2 %);
  - comparar el tamaño de algunas carpetas con un recorrido;
  - crear, crecer y borrar un archivo temporal y ver que el journal lo refleja en menos de 2 s.
- **Rendimiento:** `ALPHADISK_BENCH=<archivo>` anota los tiempos de indexado, carga del índice guardado,
  búsquedas típicas y RAM.
- **Interfaz:** vitest para la lógica pura (formatos, reparto de celdas de la grilla, atajos), y capturas
  por CDP (`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=…`) como en AlphaTerm.
- **Papelera:** probar solo sobre una carpeta temporal creada por el test.

## 7. Empaquetado y forma de trabajo

- **Repo:** git nuevo en `Desktop\AlphaDisk`, solo local; GitHub cuando el usuario decida.
- **Versiones:** `build-release.bat` + `scripts/release.mjs` + `scripts/install.mjs`, adaptados de
  AlphaTerm. Instala en `%LOCALAPPDATA%\AlphaDisk\versiones\<v>` y deja el acceso directo «AlphaDisk <v>»
  en el escritorio. Los .bat con CRLF.
- **Textos:** comentarios y nombres de archivo en inglés; textos de la interfaz en español dentro de `t()`
  (copiando el módulo de AlphaTerm), sin traducciones todavía.
- **Documentación:** `CLAUDE.md` del proyecto con estado, cómo correr, gotchas y decisiones tomadas.
- **Perfiles de compilación:** los de AlphaTerm (`release` con LTO; `dev` con `line-tables-only`).

## 8. Lo que queda al constructor

- La biblioteca para la MFT. Puede ser parser propio (recomendado por velocidad y control) o el crate
  `ntfs`, siempre que cumpla las metas.
- El layout exacto de los arreglos en memoria y el formato del índice guardado.
- La implementación de la grilla (CSS o canvas) y de la lista virtualizada.
- Las listas exactas de extensiones por categoría.
- Los tamaños de bloque de lectura y el paralelismo.

## 9. Decisiones mías (no las pidió el usuario; corregibles)

- Nombre de trabajo «AlphaDisk» y carpeta `Desktop\AlphaDisk`.
- Totales y orden por **tamaño en disco** (asignado), para que la grilla sume lo usado del volumen. El
  tamaño real aparece en el tooltip cuando es distinto.
- Hardlinks: suman una sola vez.
- «Descargas» no es una categoría (es una ubicación): aparece en Carpetas y en Limpieza.
- ↵ muestra en el Explorador (como la captura) y Ctrl+↵ abre.
- La Papelera no se vacía desde la app, y «Desinstalar» abre la Configuración de Windows.
- Si el USN journal no está activo no se crea: se reindexa periódicamente.
- Al abrir sin admin, la app pide el aviso de Windows ella misma. Si se cancela, sigue en modo lento en
  vez de no abrir.
- La primera vez se elige el disco (C: preseleccionado) y queda recordado.
- Google Drive: recorrido de baja prioridad y nueva pasada cada 15 min si los cambios en vivo no andan.
- En Limpieza nada viene marcado.
- Proyectos anidados: gana la carpeta más interna; un `.git` roto (sin `HEAD`) no cuenta.
- Zonas protegidas de la papelera (5.8): se ven pero no se borran.
