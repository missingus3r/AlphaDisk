# AlphaDisk con GPUI contra Tauri: mediciones

05/12/2026, rama `gpui`. Diseño `docs/es/specs/2026-12-04-alphadisk-gpui-design.md`, plan `…-gpui-plan.md`.

## Veredicto

**GPUI convence.** El criterio del usuario era usar al menos un 40 % menos de RAM total (PSS + memoria de GPU de todo
el árbol de procesos), en reposo y buscando. La versión GPUI usa **un 47 % menos en reposo** y **un 49 % menos
buscando**. Los rangos de las tres corridas no se tocan. Además gasta menos CPU (−39 % en reposo, −35 % buscando).
El ejecutable es el doble de grande (14,1 contra 6,9 MB), pero no necesita las 104 bibliotecas de WebKitGTK que carga
la versión Tauri (208 MB en disco).

## Cómo se midió

- PC: Ubuntu 26.04, GNOME en Wayland, GPU Intel integrada, pantalla con escala 2. Volumen indexado: `/` (~379 mil
  archivos).
- Tres apps: la Tauri compilada desde esta rama (0.2.3 + `--measure-queries` + la feature `tauri-app`), la GPUI
  (`gpui-app/`, solo la pestaña Buscar), y como control la 0.2.3 instalada (solo en reposo).
- `node scripts/measure-gpui.mjs --runs 3`. Cada corrida arranca la app con una copia nueva de la carpeta de datos
  (mismo `settings.json` y mismo índice guardado), espera el recorrido de `/` (línea `index / walk` del bench) y 5 s
  más, y muestrea una vez por segundo:
  - **reposo:** 60 s con la ventana abierta y quieta;
  - **buscando:** 12 búsquedas fijas (`scripts/measure-queries.txt`: `a`, `e`, `txt`, `tipo:video`, `tamaño:>100mb`,
    `fecha:semana`, `en:Descargas`, `.rs`, `node_modules`, `config`, `ext:pdf`, `lib`), una cada 2 s. Las escribe la
    propia app en el cuadro (el script crea el archivo cuando termina el reposo);
  - **después:** 30 s quieta otra vez.
- Memoria: **PSS** sumado de todo el árbol de procesos (`/proc/<pid>/smaps_rollup`). En Tauri el árbol es `alphadisk`
  + `WebKitWebProcess` + `WebKitNetworkProcess` (y al principio `bwrap` y `glycin-svg`, que terminan solos). **GPU**:
  los `drm-total-*` de `/proc/<pid>/fdinfo`, una vez por cliente DRM (en esta GPU integrada esa memoria sale de la
  RAM). **Total** = PSS + GPU, que es lo que decide.
- CPU: `utime + stime` de todo el árbol en la fase, como porcentaje de un núcleo.
- Mediana de 3 corridas, con mínimo y máximo. El orden de las apps rota en cada corrida.

## Resultados

Mediana (mínimo–máximo) de las 3 corridas, en MB.

| App | Fase | Total (PSS+GPU) | PSS | GPU | RSS | CPU % | Procesos |
|---|---|---|---|---|---|---|---|
| Tauri (rama) | reposo | 528,5 (525,3–538,7) | 251,1 (249,9–252,2) | 277,4 (275,4–286,4) | 507,8 | 5,6 (4,7–5,6) | 6 |
| Tauri (rama) | buscando | 605,6 (597,3–607,8) | 271,6 (270,4–272,0) | 335,2 (325,3–336,2) | 523,8 | 16,5 (12,3–18,3) | 3 |
| Tauri (rama) | después | 565,5 (560,2–587,5) | 274,0 (272,9–274,5) | 291,5 (285,7–314,6) | 526,1 | 4,8 (2,2–8,3) | 3 |
| GPUI | reposo | **279,0** (277,8–279,7) | 103,1 (102,0–103,8) | 175,8 | 140,0 | 3,4 (2,4–4,9) | 1 |
| GPUI | buscando | **310,4** (298,1–310,4) | 134,6 (122,3–134,6) | 175,8 | 171,4 | 10,7 (8,3–11,5) | 1 |
| GPUI | después | 315,7 (302,5–317,0) | 139,9 (126,7–141,1) | 175,8 | 176,8 | 2,7 (2,0–3,4) | 1 |
| Tauri 0.2.3 instalada (control) | reposo | 529,5 (528,4–531,5) | 252,0 (251,4–254,7) | 276,8 (276,5–278,1) | 509,3 | 5,1 (5,0–5,7) | 6 |

Diferencia de GPUI contra Tauri (medianas):

| | Reposo | Buscando | Después |
|---|---|---|---|
| Total (PSS + GPU) | **−47 %** | **−49 %** | −44 % |
| Solo PSS | −59 % | −50 % | −49 % |
| RSS | −72 % | −67 % | −66 % |
| CPU | −39 % | −35 % | −44 % |

- **Control:** la 0.2.3 instalada y la Tauri de la rama dan lo mismo (529,5 contra 528,5 MB en reposo, rangos
  superpuestos). Separar el motor de Tauri con la feature no cambió la app; el binario de la rama mide igual que el
  instalado (7,2 MB, solo cambia el comando de medición).
- **GPU:** la de GPUI es fija (175,8 MB: los búferes de Vulkan de la ventana y los atlas de glifos). La de WebKit
  sube al buscar (de 277 a 335 MB) y no vuelve del todo. Aun sin contar la GPU, GPUI usa la mitad de PSS o menos.
- **Después de buscar** GPUI queda unos 37 MB arriba del reposo (filas y texto en caché); Tauri unos 37 MB.

### Tamaño

| | Tauri | GPUI |
|---|---|---|
| Ejecutable (stripped, LTO) | 6,9 MB | 14,1 MB |
| Bibliotecas dinámicas | 122 | 20 |
| Bibliotecas que solo carga esa app | 104, 208 MB en disco (`libwebkit2gtk-4.1` 94 MB, `libicudata` 33 MB, `libjavascriptcoregtk` 32 MB, `libgtk-3` 7 MB…) | 2, 0,2 MB (`libxcb-xkb`, `libxkbcommon-x11`) |

El ejecutable GPUI es el doble porque lleva adentro el renderizador (blade/Vulkan), la maquetación y el texto
(cosmic-text). La app Tauri es chica porque usa WebKitGTK del sistema: en Ubuntu ya está instalado, pero en una PC
sin él son 208 MB más. En Windows la cuenta cambia (WebView2 viene con el sistema) y habría que medir ahí.

## Qué le falta a la versión GPUI

Se midió solo lo que las dos hacen igual (la pestaña Buscar). La versión GPUI no tiene:

- las otras 7 pestañas (Grandes, Carpetas, Tipos, Proyectos, Limpieza, Apps, Mapa), que se ven pero no hacen nada;
- marcar, papelera, abrir con Ctrl+↵, elegir o agregar discos, primera vez, avisos de actualización, ayuda `?`,
  toasts y modales;
- barra de desplazamiento, tooltips de la grilla, y redimensionar la ventana desde los bordes (con decoraciones del
  lado del cliente en Wayland hay que implementarlo; el botón de maximizar sí anda).

La versión Tauri que se midió tiene todo eso cargado (el JavaScript de las 8 pestañas son 121 KB), pero en las fases
medidas solo trabaja Buscar. El motor y el índice son los mismos en las dos (unos 20–50 MB del total).

Diferencias de aspecto: la fuente es Noto Sans en vez de Ubuntu Sans, porque gpui 0.2.2 no aplica los pesos de las
fuentes variables en Linux y las cifras salían sin negrita. Noto es más ancha: con los 4 discos de esta PC, la fila
de discos queda de a 2 en vez de 3 y 1. Las capturas lado a lado se hicieron con datos reales del disco y por eso
**no están en el repo** (regla del repo público); se pueden repetir con la receta de `gpui-app/README.md`.

## Problemas encontrados

- `gpui` 0.2.2 (la última en crates.io, de octubre de 2025) no compila con el `libc` actual: arrastra `xattr` 0.2.3,
  que usa `ENOATTR`. Se parcheó (`gpui-app/patches/`, `ENODATA`, el mismo errno). Seguir con 0.2.2 a largo plazo es
  un riesgo: lo vivo está en el repo de Zed o en forks.
- En Xvfb con Vulkan por software la ventana sale negra; las capturas se hacen por Xwayland.
- Sin fuente variable (ver arriba).

## Qué significa para AlphaTerm

AlphaTerm tiene el mismo perfil: su meta de RAM (< 120 MB) nunca se cumplió por el WebView (~225 MB en Windows). Si
la proporción se repite, una versión GPUI quedaría cerca de la meta. Dos cosas a tener en cuenta:

- la terminal se haría con `alacritty_terminal` (como Zed), y
- **el navegador integrado con marcado no se puede portar**: GPUI no tiene WebView.

Antes de portar habría que decidir qué hacer con ese panel, y medir también en Windows, donde WebView2 se comparte
con el sistema.
