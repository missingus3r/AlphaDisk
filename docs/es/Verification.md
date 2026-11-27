# Verificación de AlphaDisk

Números medidos en la máquina de desarrollo, contra las metas de rendimiento del diseño
(`docs/es/specs/2026-11-24-alphadisk-design.md`). Lo que no se cumple queda marcado como no cumplido.

## Tarea 9 — lectura de C: por MFT (25/11/2026)

**Cómo se corrió**

- Compilado sin admin, desde `src-tauri`: `cargo test --release --test live_c --no-run`.
- Corrido como admin desde la raíz del repo (se aceptó el aviso de Windows):
  `node scripts/run-elevated.mjs "C:\Users\usuario\Desktop\AlphaDisk\src-tauri\target\release\deps\live_c-1e9db54ee6570297.exe" --ignored --nocapture --test-threads=1`
- Resultado: 4 tests pasaron, 0 fallaron, en 28,65 s.
- El volumen se lee con un handle de solo lectura. Lo único que se escribió fue una carpeta de prueba en
  `%TEMP%`, que el test borró al terminar.

**Disco**

- C: es NTFS de 930 GB, en un NVMe Kingston.
- Clúster de 4096 bytes y registros de la MFT de 1024 bytes.

**Resultados**

| Medida | Meta | Resultado | Estado |
|---|---|---|---|
| Escaneo completo de C: por la MFT | < 15 s | 7,19 s (6,61 s de lectura y parseo, 0,58 s para armar el árbol) | cumplido |
| Espacio asignado contra lo usado según NTFS | diferencia < 2 % | 849,03 GB contra 850,92 GB: −0,22 % | cumplido |
| `C:\Users\usuario\Desktop\AlphaTerm\src`, MFT contra recorrido | iguales | 132 entradas en los dos, sin diferencias; 120 archivos y 980.314 bytes en los dos | cumplido |
| Archivos de prueba en `%TEMP%` | todos bien | los 2.073 nombres aparecieron en el primer escaneo | cumplido |
| Tamaño del índice | < 150 MB para 1,5 M de entradas | 502,9 MB para 4,77 M de entradas (≈ 110 bytes por entrada; a 1,5 M serían ≈ 158 MB) | **no cumplido** |
| App completa | < 400 MB | no se midió la app; solo el proceso de test llegó a 642,5 MB de memoria en uso y 974,8 MB comprometidos | **no cumplido** (seguro, por lo de arriba) |

**La meta de memoria no se cumple en este C:.**
- El índice ocupa 503 MB para 4,77 M de entradas, unos 110 bytes por entrada, y la meta era 150 MB para 1,5 M.
- Con eso solo ya se pasan los 400 MB de la app completa.
- Queda para la revisión final.

**Números del escaneo**

- Archivos: 3.704.011. Entradas: 4.774.095 (cada nombre de hardlink es una entrada). Carpetas: 786.126.
- Registros de la MFT: 4.941.056.
  - 381.097 libres, que se saltean.
  - 622 dañados, que también se saltean y se cuentan aparte.
- Lo que NTFS dice del volumen: 243.813.503 clústeres en total, 20.749.657 libres y 6.131 reservados.
  - Usado = (total − libres) × 4096 = 913.669.513.216 bytes.
  - La suma del índice, `alloc(ROOT)`, da 911.638.142.976 bytes.

**Archivos de sistema**

| Archivo | Ocupa |
|---|---|
| `$MFT` | 4,71 GB (5.059.641.344 bytes) |
| `$LogFile` | 64 MB |
| `$Bitmap` | 29 MB |
| `$Secure` | 22 MB |
| `$Extend` | 170 MB: `$Deleted` 102 MB, `$UsnJrnl` 35 MB, `$RmMetadata` 34 MB |
| `$BadClus` | 0, como se esperaba (ver abajo) |

**Lo más grande en la raíz**

| Carpeta o archivo | Ocupa |
|---|---|
| `Users` | 504,23 GB |
| `Program Files` | 135,24 GB |
| `ProgramData` | 60,10 GB |
| `Windows` | 56,73 GB |
| `Program Files (x86)` | 37,06 GB |
| `pagefile.sys` | 28,00 GB |
| `hiberfil.sys` | 12,46 GB |
| `System Volume Information` | 5,72 GB |

**Archivos de prueba en `%TEMP%`**
- Se armaron 11 casos: carpetas anidadas, datos residentes, un archivo grande, dos fragmentados, hardlinks de
  4 y de 61 nombres (este último fuerza `$ATTRIBUTE_LIST`), un nombre con «ñ» y emoji, un stream alternativo,
  un archivo disperso, 2000 archivos en una carpeta y uno creado y borrado.
- Todos dieron lo esperado:
  - la carpeta suma 2010 archivos y 17.612.579 bytes, con cada hardlink contado una vez;
  - `sparse.bin` mide 10 MiB y ocupa 65.536 bytes;
  - el stream alternativo de `withstream.txt` suma 4096 bytes asignados y no cambia el tamaño;
  - el archivo borrado no aparece.

**De dónde sale el −0,22 % (unos 1,9 GB)**
- Los índices de las carpetas (`$INDEX_ALLOCATION`) no se cuentan como espacio de ningún archivo. Con 786.126
  carpetas, eso explica la mayor parte.
- `$BadClus:$Bad` abarca todo el volumen como una sola corrida dispersa, y NTFS no siempre la marca dispersa.
  El lector la cuenta como 0: si no, C: daría el doble.

**Los 622 registros «dañados»**
- Son lugares de la MFT que empiezan con la firma `FILE` o `BAAD`, pero cuyo registro no se puede leer. Casi
  siempre es porque el update sequence (fixup) no coincide al final de cada tramo de 512 bytes; menos seguido,
  una estructura que no cierra.
- Son el 0,013 % de los registros. No se revisó uno por uno qué son. Lo más probable:
  - registros que NTFS estaba escribiendo justo cuando se leyeron: la lectura del volumen en crudo ve el
    disco mientras Windows lo usa;
  - registros libres con restos de una escritura vieja.
- Si alguno está en uso, ese archivo falta en el índice hasta que se lea de nuevo. Con el USN journal (tarea 10)
  se podría volver a leerlos con `FSCTL_GET_NTFS_FILE_RECORD`, que pasa por la caché de NTFS.
- **Corrección (tarea 10):** no eran registros a medio escribir. Era un error del lector, que rechazaba los
  tramos siguientes de los archivos dispersos o comprimidos (ver abajo). Arreglado, C: da 0 dañados.

**Pendiente**
- La prueba a mano de la app compilada en release, con el aviso de Windows (aceptar y cancelar), quedó para
  después de la tarea 11.

## Tarea 10 — cambios en vivo por el USN journal (25/11/2026)

**Cómo se corrió**

- El mismo exe de tests compilado sin admin (`cargo test --release --test live_c --no-run`), corrido como admin
  con `node scripts/run-elevated.mjs "<exe>" --ignored --nocapture --test-threads=1 <filtro>`. Se aceptó el
  aviso de Windows. Fueron dos corridas:
  - corrida 1: filtro `live_usn`;
  - corrida 2: filtro `live_usn live_c_mft_scan`, después de arreglar el lector.
- Del volumen solo se lee:
  - `FSCTL_QUERY_USN_JOURNAL`, `FSCTL_READ_USN_JOURNAL` y `FSCTL_GET_NTFS_FILE_RECORD`;
  - el journal nunca se crea ni se borra.
- Lo único que se escribió fueron carpetas de prueba en `%TEMP%`, que los tests borraron al terminar.
- Registros: `.superpowers/sdd/2026-11-25-alphadisk-plan/t10-live-run1.log` y `t10-live-run2.log`.

**Resultados**

| Medida | Meta | Resultado | Estado |
|---|---|---|---|
| Archivo nuevo de 1 MiB en `%TEMP%`, encontrado por la búsqueda | < 2 s | 194 ms (corrida 1: 218 ms), en su carpeta real | cumplido |
| El mismo archivo crece a 2 MiB | < 2 s | 185 ms (183 ms); mismo id | cumplido |
| Se borra y desaparece | < 2 s | 207 ms (207 ms); la fila vieja queda marcada borrada, con su nombre | cumplido |
| Escaneo completo de C: por la MFT | < 15 s | 8,96 s (8,23 s de lectura y parseo, 0,74 s para armar el árbol) | cumplido |
| Espacio asignado contra lo usado según NTFS | diferencia < 2 % | 849,15 GB contra 851,04 GB: −0,22 % | cumplido |
| Registros dañados en el escaneo | ninguno en uso perdido | 0 dañados (antes 622), 0 en uso sin leer, 0 sin runs | cumplido |
| Registros leídos por `FSCTL_GET_NTFS_FILE_RECORD` | todos se leen | 0..65.536: 65.532 en uso, 0 fallan, 0 sin runs | cumplido |

**El motor sobre C: (corrida 2)**

- «Al día» en 7,45 s, en modo MFT, siguiendo el journal.
- Índice de 3.703.776 archivos en 527.383.292 bytes (503 MB). La meta de memoria sigue sin cumplirse (ver la
  tarea 9).
- Después del escaneo, en 93 ms:
  - vuelve a leer por NTFS los registros dañados, que fueron 0;
  - repasa el último MiB del journal anterior al escaneo, que eran 335 archivos cerrados, para lo que NTFS
    todavía no había escrito al disco.
- El escaneo tardó 8,96 s, contra 7,19 s en la tarea 9. Sigue debajo de la meta. No se investigó: puede ser
  variación entre corridas.

**Cómo entrega NTFS los registros (`FSCTL_GET_NTFS_FILE_RECORD`)**
- Con los fixups ya aplicados: 65.532 de 65.532 (corrida 2) y 8.188 de 8.188 (corrida 1). La decisión R7 era
  correcta.
- Por las dudas, `read_record` igual mira si vienen crudos (`has_raw_fixups`) y anda en los dos casos.

**Error encontrado y arreglado sobre el C: real**
- **Síntoma (corrida 1):** de los registros 0..8192 leídos por NTFS, 38 en uso no se podían leer: «malformed
  NTFS runlist» (por ejemplo el 118, el 313 y el 1158).
- **Causa:** en un atributo no residente disperso o comprimido, el tamaño comprimido (en el byte 0x40, con una
  cabecera de 0x48 bytes) está **solo en el tramo de VCN 0**. Los tramos siguientes, casi siempre en registros
  de extensión de archivos fragmentados, tienen la cabecera corta de 0x40 bytes, con los runs justo después.
  El lector exigía 0x48 en todos y los rechazaba.
- **El escaneo en crudo tenía el mismo error.** Esos son los 622 registros «dañados» de la tarea 9: con el
  arreglo pasaron a 0. Se perdían los nombres que guardaban (algún hardlink). El espacio casi no cambiaba,
  porque los tramos siguientes no llevan tamaños.
- **Arreglo:**
  - el tamaño comprimido se lee solo del tramo de VCN 0, y solo si su cabecera llega a 0x48;
  - un runlist que no se puede leer ya no tira el registro: quedan sus nombres y tamaños, marcado
    `lost_runs`. Para `$MFT`, esos runs sí hacen falta, y el lector sigue fallando si están mal.
- **Contadores nuevos del escaneo:** `bad_in_use` (registros en uso que no se pudieron leer) y `lost_runs`.
  Los dos dieron 0 en C:.

**Pendiente**
- `live_usn_read_record_on_real_records` falló en la corrida 2 después de todas las comprobaciones de arriba,
  por un error del propio test: abría la carpeta temporal sin `FILE_FLAG_BACKUP_SEMANTICS` («acceso denegado»).
  - El arreglo se probó sin admin (`known_files_setup_without_admin` ahora usa esa función con carpetas).
  - Le faltan las comprobaciones de archivos conocidos: nombres, padres, tamaños y los dos hardlinks por
    número de registro.
  - Se vuelve a correr con toda la suite viva después de la tarea 11.

## Tarea 11 — índice guardado y puesta al día al abrir (25/11/2026)

**Sin admin: índice sintético de 4,8 M de entradas**

- Test ignorado, en release: `cargo test --release --lib snapshot_load_4_8m -- --ignored --nocapture`.
- La forma de C: más o menos: una carpeta cada diez, árbol de unos 7 niveles, nombres de ~20 bytes (casi
  todos con mayúsculas, uno de cada ocho con tilde), cada entrada con su registro de la MFT y 1 % de hardlinks.

| Medida | Meta | Resultado | Estado |
|---|---|---|---|
| Cargar el índice guardado (archivo ya en la caché de Windows) | < 1,5 s | 603 ms (otras dos cargas: 736 y 731 ms) | cumplido |
| Guardarlo (al cerrar, y cada 10 min) | < 1–2 s | 202 ms | cumplido |
| Tamaño del archivo | — | 248,7 MB (54,3 bytes por entrada) | — |
| Memoria extra al guardar | sin copia del índice | ~19 MB (el mapa de ids viejos a nuevos) + 2 MB de búferes | cumplido |
| Memoria al cargar | sin copia del índice | lo que ocupa el índice (474 MB) + búferes de 1 MB | cumplido |

**Pendiente (UAC: a mano)**

- `live_snapshot_reopens_c_and_catches_up` (en `tests/live_c.rs`): indexa C: por la MFT, cierra (guarda),
  borra y crea un archivo en `%TEMP%`, abre de nuevo y mide cuándo hay datos y cuándo queda al día por el
  journal. Se corre con la suite viva.
- Abrir el build, cerrarlo y abrirlo de nuevo con `--bench`: datos en pantalla en menos de 2 s (líneas
  `snapshot load C:` y `usn resume C:`).

## Tarea 11 — índice guardado y puesta al día sobre C: (25/11/2026)

Corrida elevada de toda la suite en vivo (`live_c-aeb46130fe68c1f3.exe --ignored --nocapture --test-threads=1`, aviso de Windows aceptado a mano): **7 de 7 pasan** (45 s).

| Meta | Resultado |
|---|---|
| Índice completo de C: por MFT < 15 s | 6,8 s (6,1 s lectura y parseo + 0,7 s árbol) |
| Total vs. usado de NTFS < 2 % | −0,222 % (849,77 GB vs. 851,66 GB) |
| Registros perdidos | 0 dañados, 0 en uso sin parsear, 0 sin corridas |
| Guardar el índice | 274 ms, 275 MB (`f6cf0145.bin`) |
| Cargar el índice guardado | 785 ms (< 2 s) |
| Puesta al día por USN al reabrir | 109 cambios en 110 ms |
| Cambios en vivo < 2 s | crear 202 ms, crecer 205 ms, borrar 172 ms |
| Memoria del índice | 503 MB para 4,77 M entradas — **no cumple** (pendiente de la revisión final) |

`live_usn_read_record_on_real_records` (pendiente de la tarea 10) pasó: 0 fallas de parseo en la muestra.
La prueba manual de la app instalada (aviso al abrir, modo rápido, «Al día», reabrir, cancelar el aviso → modo lento) queda para la verificación final (tarea 18).

## Tarea 14 — abrir, mostrar y papelera (25/11/2026)

Hecho sin admin (modo lento, app de desarrollo con CDP, índice de C: guardado):

- Buscar con archivos de prueba en `%TEMP%\alphadisk-t14-lote`: espacio marca (punto rojo, «3 marcados
  (63,1 MB)»), Supr pregunta «¿Mandar 3 elementos (63,1 MB) a la papelera?» con los nombres, y `win.ini`
  marcado aparte queda en «Quedan afuera — Es parte de Windows.». Al aceptar, los 3 van a la papelera, la
  lista se actualiza sola y aparece «3 elementos en la papelera (63,1 MB). Abrir la papelera».
- Una carpeta y un archivo adentro marcados cuentan como 1 elemento. Esc cancela y las marcas quedan; Esc
  con el cuadro vacío las borra; «Desmarcar» también.
- Supr sobre `C:\Windows\win.ini` solo: no pregunta, avisa «no se puede mandar a la papelera. Es parte de
  Windows.» y el archivo sigue ahí.
- ↵ abre el Explorador con el archivo seleccionado; Ctrl+↵ sobre una carpeta la abre en el Explorador.
- Carpetas: ↵ sobre una carpeta sigue entrando; Grandes: marcas y Esc iguales.

**Pendiente (UAC: a mano)** — en la app elevada (modo rápido):

1. Abrir la app **sin** `ALPHADISK_NO_ELEVATE` (`npx tauri dev`, que compila sin admin, o el exe release):
   al abrir se relanza elevada. Aceptar el aviso de Windows; el encabezado no dice «Modo lento».
2. Buscar un `.txt` propio (por ejemplo uno en el Escritorio), foco en la lista, **Ctrl+↵**: se abre el Bloc
   de notas. En el Administrador de tareas → Detalles, botón derecho en los encabezados → «Seleccionar
   columnas» → «Elevado»: `notepad.exe` dice **No** (y `alphadisk.exe` dice Sí).
3. **↵** sobre el mismo archivo: se abre una ventana del Explorador con el archivo seleccionado, y
   `explorer.exe` de esa ventana tampoco es elevado (la ventana es del Explorador del escritorio).
4. Si el escritorio no responde (Explorador cerrado), sale el aviso rojo «El escritorio de Windows no
   respondió…» y no se abre nada.

## Verificación final de la 0.1.1 (26/11/2026)

Versión instalada `%LOCALAPPDATA%\AlphaDisk\versiones\0.1.1`, acceso directo «AlphaDisk 0.1.1». Con admin: el usuario
aceptó los avisos de Windows. Memoria medida como bytes privados (lo que el proceso ocupa de verdad) y, aparte, la
suma de working sets que muestra el Administrador de tareas.

| Meta del diseño | Medido | ¿Cumple? |
|---|---|---|
| Índice completo de C: < 15 s | 7,1 s en la app (`index C: mft` 7061 ms); 7,8 s en el test vivo; 3,76 M archivos, 4,83 M entradas | Sí |
| Al reabrir, datos en < 2 s | 0,87 s a datos y 0,89 s al día (test vivo: índice guardado 764 ms + 95 ms de journal) | Sí |
| Búsquedas p95 < 50 ms | 25,9 ms («e», 500 k resultados), 7,3 ms («foto»), 7,8 ms («ext:mp4 >100mb») sobre 1,5 M, release | Sí |
| Un cambio se ve en < 2 s | crear 214 ms, crecer 192 ms, borrar 189 ms (USN) | Sí |
| Índice < 150 MB | 507–532 MB para 4,83 M de entradas (~110 B por entrada) | **No** |
| App completa < 400 MB | con admin, C: + Drive: app 562 MB + WebView 248 MB = **810 MB privados** (982 MB de working set) | **No** |
| Drive en Buscar con la etiqueta «Drive», sin sumar a la grilla de C: | «COVIPALACIO» → carpetas y archivos de `G:\My Drive` con «Drive»; la grilla y el total son solo de C: | Sí |

Más detalle:

- Test vivo completo con admin (`live_c`, 7/7): diferencia con el espacio usado según NTFS −0,221 %; 0 registros
  dañados; el índice guardado se recupera con lo creado y lo borrado mientras la app estaba cerrada.
- Abrir y mostrar desde un proceso con admin (`live_open_and_reveal_from_admin_are_not_elevated`, nuevo): lo que
  abre Ctrl+↵ corre con integridad media (sin admin) en 0,8 s; la ventana del Explorador de ↵ es de un proceso sin
  admin, en 0,8 s.
- Google Drive (G:): primer recorrido 533 s para 263.735 archivos (Drive lista lento, ~500 archivos/s); con la caché
  de Drive ya caliente, 14,7 s. Ya no se indexa la carpeta interna `G:\.Encrypted` (duplicaba cada carpeta).
- Modo lento (sin admin), C: + Drive: recorrido de C: 51 s para 3,87 M archivos (26,5–31,5 s en corridas sin Drive),
  índice 459 MB; memoria privada app 490 MB + WebView 233 MB = 724 MB. Muestra «Modo lento (sin admin)» y «Abrir como
  admin».
- Memoria: la revisión final encontró y arregló ~390 MB de más (las columnas del índice duplicaban su capacidad con el
  primer cambio en vivo). Lo que queda es el tamaño del índice para un C: de 3,8–4,8 M de entradas (el diseño suponía
  1–2 M) más el WebView. Plan para bajarlo en la 0.2: `CLAUDE.md`, «Para la 0.2».

No verificado a mano: cancelar el aviso de admin al abrir (debería seguir en modo lento con «Abrir como admin»); el
modo lento sí se vio, abierto sin admin.

## Línea de base de la 0.2 (0.1.3, 26/11/2026)

Medida con el código del índice de la 0.1.3, antes de tocar el diseño. Búsqueda con `SortKey::Match`, 20 corridas por
consulta (más una de calentamiento en C:), build release.

| Medida | Sintético | C: real |
|---|---|---|
| Entradas | 300.000 (memoria), 1,5 M (búsqueda) | 4.750.723 |
| Bytes por entrada | 113,7 B (índice 32,5 MB) | 109,2 B (índice 494,9 MB) |
| `e` (p95) | 42,4 ms (977.521 resultados) | 321,3 ms (3.172.518) |
| `foto` (p95) | 5,0 ms (12.506) | 11,5 ms (31) |
| `ext:mp4 tamaño:>100mb` (p95) | 6,6 ms (93.776) | 3,3 ms (209) |
| `Reporte` (p95) | 6,7 ms (93.750) | no se midió en C: |
| `Microsoft` (p95) | no se midió en el sintético | 25,8 ms (177.354) |
| `a\img_` (p95) | 113,7 ms (51.461) | no se midió en C: |
| `system32\drivers` (p95) | no se midió en el sintético | 227,3 ms (5.098) |

En C: real, la consulta «e» (3,17 M de resultados) y los términos con `\` ya están muy por encima de los 50 ms en la
0.1. Los 26 ms que se publicaron para la 0.1 salían del índice sintético de 1,5 M, que es más chico y más fácil que
C:. El sintético nuevo ya muestra lo mismo en `a\img_` (114 ms).

Cómo se corrió cada medida (el exe vivo es `live_c-<hash>.exe`):

- Bytes por entrada sintético: `cargo test --lib heap_bytes_per_entry_realistic -- --nocapture` (`realistic_index(300_000)`).
- Búsqueda sintética: `cargo test --release --lib search_1_5m_p95 -- --ignored --nocapture` (`realistic_index(1_500_000)`).
- C: real: compilar sin admin con `cargo test --release --test live_c --no-run` y correr el exe elevado:
  `node scripts/run-elevated.mjs "<live_c-<hash>.exe>" --ignored --nocapture --test-threads=1 live_c_index_bytes_and_search_p95`.

## Verificación de la 0.2.0 (26/11/2026)

Con admin, en el C: real, con la suite viva completa (`node scripts/run-elevated.mjs "<live_c-<hash>.exe>" --ignored
--nocapture --test-threads=1`): **9 de 9 pasan** (54 s). La medida de memoria y búsqueda se corrió también sola, igual
que la línea de base, y dio lo mismo.

| Meta | 0.1 (línea de base) | 0.2.0 | Cumple |
|---|---|---|---|
| Índice ≤ 70 B por entrada | 109,2 B (494,9 MB) | **68,9 B (312,4 MB, 4.752.988 entradas)** | sí |
| `e` p95, ≤ 1,10 × la 0.1 | 321,3 ms | 161,6 ms (0,50 ×) | sí |
| `foto` p95 | 11,5 ms | 9,7 ms (0,84 ×) | sí |
| `ext:mp4 tamaño:>100mb` p95 | 3,3 ms | 3,2 ms (0,97 ×) | sí |
| `Microsoft` p95 | 25,8 ms | 27,3 ms (1,06 ×) | sí |
| `system32\drivers` p95 | 227,3 ms | 47,3 ms (0,21 ×) | sí |
| Índice completo de C: ≤ 15 s | 7,1 s | 6,6 s (lectura 5,9 s, árbol 0,7 s) | sí |
| Total contra lo usado por NTFS | −0,22 % | −0,222 % | sí |
| Datos al reabrir ≤ 2 s | 0,87 s | 0,60 s | sí |
| Un cambio se ve en ≤ 2 s | 214 / 192 / 189 ms | 214 / 175 / 199 ms (crear / crecer / borrar) | sí |
| MFT contra recorrido (carpeta `src` del repo) | iguales | iguales (51 entradas, 43 archivos) | sí |
| Abrir y mostrar nunca como admin | sí | sí (integridad media; Explorador sin elevar) | sí |

Contra los 50 ms del diseño original: `e` (3,2 M de resultados) sigue arriba (162 ms), `system32\drivers` queda en el
límite (47 ms) y el resto está muy por debajo.

**Qué se hizo para llegar** (diseño `specs/2026-11-26-alphadisk-0.2-design.md`):

- A: fechas y tamaño asignado en u32, este en unidades del volumen.
- C: hijos por ordinal de carpeta.
- D: totales de carpeta compactos, sin el asignado repetido (es la suma de las categorías): 52 B por carpeta.
- B + E: minúsculas al vuelo para los nombres ASCII, copia solo para los no ASCII; comparación sin pasar a minúsculas.
- F: ordinal de carpeta por rango sobre un vector de bits.
- G: tamaño en u32 con un mapa para los archivos de 4 GiB o más.
- La búsqueda lee directo el tamaño y el asignado de las carpetas, y desempata por los primeros 8 bytes del nombre.

En el camino de la verificación hubo dos corridas que no cumplían: 70,2 B por entrada, y `e`/`ext:` hasta 1,4 × más
lentas. La causa era que el orden y el filtro de tamaño armaban la vista entera de cada carpeta. Se arregló antes de esta
corrida.

**La versión instalada** (`%LOCALAPPDATA%\AlphaDisk\versiones\0.2.0`, abierta desde el acceso directo con
`--bench`; el usuario aceptó el aviso de Windows):

- Primera vez: `snapshot rejected C:` y `G:` (índices de la 0.1, formato 1). C: se rehace por la MFT en 7,1 s
  (3.701.144 archivos, índice 327,6 MB) y G: por recorrido en 15,4 s (263.735 archivos, 16,5 MB). Al cerrar se guardan
  los dos (C: 234 MB en disco, G: 13 MB).
- Memoria privada de la app (la parte de Rust, sin la WebView): 365 MB, contra 562 MB de la 0.1.1.
- Segunda vez: `snapshot load C:` en 723 ms y `G:` en 45 ms; el journal se pone al día en 51 ms (129 registros).

## Linux (26/11/2026)

Notebook con Ubuntu 26.04 (GNOME, Wayland), NVMe de 512 GB, `/` en ext4 sobre LVM con 316 k archivos y 43 k carpetas.
Build release, sin root, con el código de la 0.1.3: con el índice de la 0.2 todavía no se volvió a medir en Linux. Test vivo `live_linux` (`cargo test --release --test live_linux -- --ignored --nocapture`).

| Meta del diseño | Medido en Linux | ¿Cumple? |
|---|---|---|
| Índice completo < 15 s | 0,56 s para `/` (316.630 archivos, 105,7 GB); en el build de desarrollo, 1,3 s | Sí |
| Al reabrir, datos en < 2 s | 36 ms al índice guardado en pantalla (guardar: 23 ms) | Sí |
| Búsquedas p95 < 50 ms | p50 3,2 ms, p95 25,2 ms, máximo 28,2 ms (12 búsquedas × 3, entre ellas «a», «e», «.so», «>100mb») | Sí |
| Un cambio se ve en < 2 s | crear 225 ms, borrar 189 ms (inotify) | Sí |
| App completa < 400 MB | motor con `/` indexado: 49 MB de RSS | Sí (falta medir con la ventana) |

Más detalle:

- inotify: 65.536 watches por usuario (`fs.inotify.max_user_watches`) alcanzan para las 43 k carpetas de `/`; el
  vigía queda al día («Al día»). Con más carpetas que el límite el volumen se recorre cada 15 min.
- Lo indexado (105,7 GB) contra lo usado: las carpetas que el usuario no puede leer (`/root`, parte de `/var/lib`)
  no se cuentan; los hardlinks cuentan una vez.
- Tests: 181 de Rust en Linux (incluye papelera real con GIO, inotify, zonas, Limpieza, Apps y una instancia), 61 de
  la interfaz (`src/linux.test.ts`). El build de Windows compila (`cargo check --target x86_64-pc-windows-msvc
  --tests`); los tests de Windows no se corrieron en esta máquina.

No verificado todavía: la prueba a mano de la ventana (las pestañas sobre `/`, Supr a la papelera, Enter en Archivos,
Desinstalar en App Center).
