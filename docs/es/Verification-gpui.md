# AlphaDisk con GPUI contra Tauri: mediciones

05/12/2026, rama `gpui`. Diseño `docs/es/specs/2026-12-04-alphadisk-gpui-design.md`, plan `…-gpui-plan.md`.

## Veredicto

**GPUI convence, con menos margen del que parecía.** El criterio del usuario era usar al menos un 40 % menos de RAM
total (PSS + memoria de GPU de todo el árbol de procesos), en reposo y buscando.

- **Solo PSS** (la memoria de los procesos): GPUI usa **un 60 % menos en reposo** y **un 54 % menos buscando**.
- **Con la memoria de GPU**, el total sale como un rango, porque WebKit comparte búferes entre sus procesos (ver
  «Memoria de GPU»): en reposo entre −39 % y −48 %, y buscando entre −43 % y −50 %. Acotando lo que de verdad se
  cuenta dos veces (como mucho 32 MiB), en reposo GPUI usa **al menos un 44 % menos**. Buscando, todo el rango
  queda arriba del 40 %.
- GPUI también gasta menos CPU: −51 % en reposo y −54 % buscando.
- El ejecutable es el doble de grande (14,2 contra 6,9 MiB). Pero en ejecución GPUI carga 46 bibliotecas
  (218 MiB, la mayor parte compartida con el sistema), y Tauri 163 (436 MiB, con WebKitGTK).

Una primera versión de este informe decía −47 % y −49 % sumando toda la memoria de GPU. La revisión final mostró que
esa suma contaba dos veces los búferes que WebKit comparte entre sus procesos; los números de abajo son de una
segunda medición con el script corregido.

## Cómo se midió

- PC: Ubuntu 26.04, GNOME en Wayland, GPU Intel integrada, pantalla con escala 2. Volumen indexado: `/` (~376 mil
  archivos).
- Tres apps: la Tauri compilada desde esta rama (0.2.3 + `--measure-queries` + la feature `tauri-app`), la GPUI
  (`gpui-app/`, solo la pestaña Buscar), y como control la 0.2.3 instalada (solo en reposo).
- `node scripts/measure-gpui.mjs --runs 3`. Cada corrida arranca la app con una copia nueva de la carpeta de datos
  (mismo `settings.json` y mismo índice guardado), espera el recorrido de `/` (línea `index / walk` del bench) y 5 s
  más, y muestrea una vez por segundo:
  - **reposo:** 60 s con la ventana abierta y quieta;
  - **buscando:** 12 búsquedas fijas (`scripts/measure-queries.txt`: `a`, `e`, `txt`, `tipo:video`, `tamaño:>100mb`,
    `fecha:semana`, `en:Descargas`, `.rs`, `node_modules`, `config`, `ext:pdf`, `lib`), una cada 2 s. Las escribe la
    propia app en el cuadro (el script crea el archivo, entero, cuando termina el reposo). Cada app anota las que
    escribió y el script exige las 12: en las 6 corridas estuvieron las 12;
  - **después:** 30 s quieta otra vez.
- Memoria: **PSS** sumado de todo el árbol de procesos (`/proc/<pid>/smaps_rollup`). En Tauri el árbol es `alphadisk`
  + `WebKitWebProcess` + `WebKitNetworkProcess` (y al principio `bwrap` y `glycin-svg`, que terminan solos). **GPU**:
  de `/proc/<pid>/fdinfo`, una vez por cliente DRM: `drm-total-*` (todo), `drm-shared-*` (lo compartido con otros
  clientes) y `drm-resident-*`. En esta GPU integrada esa memoria sale de la RAM.
- CPU: `utime + stime` de todo el árbol en la fase, como porcentaje de un núcleo.
- Mediana de 3 corridas, con mínimo y máximo. El orden de las apps rota en cada corrida.
- Unidades: MiB (1.048.576 bytes).

## Resultados

Mediana (mínimo–máximo) de las 3 corridas, en MiB. «GPU propia» es la total menos la compartida.

| App | Fase | PSS + GPU propia | PSS + GPU total | PSS | GPU total | GPU propia | CPU % | Procesos |
|---|---|---|---|---|---|---|---|---|
| Tauri (rama) | reposo | 416,5 (413,9–431,8) | 532,5 (529,9–547,8) | 255,7 (255,2–257,6) | 276,7 | 160,7 | 6,1 (5,9–7,5) | 6 |
| Tauri (rama) | buscando | 491,6 (488,8–496,2) | 607,6 (604,8–612,2) | 275,8 (275,4–278,0) | 331,8 | 215,8 | 17,7 (17,3–19,1) | 3 |
| Tauri (rama) | después | 447,3 (445,8–451,3) | 563,3 (561,8–567,3) | 279,0 (279,0–280,9) | 284,3 | 168,3 | 5,7 (4,0–5,8) | 3 |
| GPUI | reposo | **254,6** (254,4–254,9) | **278,0** (277,8–278,3) | 102,1 (101,9–102,4) | 175,8 | 152,5 | 3,0 (2,3–3,3) | 1 |
| GPUI | buscando | **279,7** (273,8–279,8) | **303,0** (297,1–303,2) | 127,2 (121,3–127,3) | 175,8 | 152,5 | 8,1 (7,9–9,0) | 1 |
| GPUI | después | 284,0 (278,0–285,3) | 307,3 (301,4–308,6) | 131,5 (125,6–132,8) | 175,8 | 152,5 | 2,6 (2,1–2,9) | 1 |
| Tauri 0.2.3 instalada (control) | reposo | 417,0 (398,3–418,3) | 533,3 (503,5–534,3) | 253,8 (238,4–255,9) | 278,5 | 162,5 | 5,7 (5,5–7,3) | 6 |

Diferencia de GPUI contra Tauri (medianas):

| | Reposo | Buscando | Después |
|---|---|---|---|
| Solo PSS | **−60 %** | **−54 %** | −53 % |
| PSS + GPU propia | −39 % | −43 % | −37 % |
| PSS + GPU total | −48 % | −50 % | −45 % |
| CPU | −51 % | −54 % | −54 % |

### Memoria de GPU

WebKitGTK dibuja la página en su proceso web, en búferes que el proceso de la ventana importa para mostrarlos. Esos
búferes figuran en los dos clientes DRM, así que sumar `drm-total` de los dos los cuenta dos veces. Por eso el total
se da como rango:

- **«PSS + GPU total»** cuenta todo: es un techo para Tauri.
- **«PSS + GPU propia»** descuenta todo lo compartido. Es un piso demasiado bajo, porque también descuenta la copia
  que sí existe y los búferes que la ventana comparte con el compositor (GNOME), que son memoria real. A GPUI le
  descuenta 23 MiB que solo comparte con el compositor.

Medición puntual de un cliente por proceso, en reposo:

- **Tauri:** el proceso de la ventana tiene 91 MiB de GPU, 84 MiB compartidos. El proceso web tiene 188 MiB,
  32 MiB compartidos.
- **GPUI:** un solo cliente, 176 MiB, 23 MiB compartidos (con el compositor).

Lo que se cuenta dos veces en Tauri es como mucho lo que comparten los dos procesos: 32 MiB, el menor de los dos. O
sea que Tauri usa al menos 532,5 − 32 ≈ 500 MiB en reposo, contra 278 MiB de GPUI (**al menos −44 %**).

### Control

La 0.2.3 instalada y la Tauri de la rama dan lo mismo: 417,0 contra 416,5 y 533,3 contra 532,5 MiB en reposo, con
rangos superpuestos. Separar el motor de Tauri con la feature no cambió la app. La app Tauri de la rama consulta el
argumento de medición cada 500 ms durante el reposo; eso le suma un poco de CPU, dentro del ruido (6,1 % contra
5,7 % de la 0.2.3, que no lo tiene).

### Tamaño

| | Tauri | GPUI |
|---|---|---|
| Ejecutable (stripped, LTO) | 6,9 MiB | 14,2 MiB |
| Bibliotecas cargadas en ejecución (todo el árbol) | 163, 436 MiB | 46, 218 MiB |
| Las que solo carga esa app | 124, 260 MiB: `libwebkit2gtk-4.1` 90, `libgallium` (Mesa GL) 48, `libicudata` 32, `libjavascriptcoregtk` 31, `libgtk-3` 7, `librsvg` 5… | 7, 42 MiB: `libvulkan_intel` 26, `libvulkan_lvp` 15, `libvulkan` 0,6… |

Las bibliotecas salen de lo que cada proceso tiene mapeado (`/proc/<pid>/maps`), así entran también los drivers que
se cargan en ejecución (Vulkan en GPUI, GL en WebKit), que `ldd` no muestra. El ejecutable GPUI es el doble porque
lleva adentro el renderizador (blade/Vulkan), la maquetación y el texto. La app Tauri es chica porque usa WebKitGTK
del sistema: en Ubuntu ya está, pero en una PC sin él son unos 260 MiB más. En Windows la cuenta cambia (WebView2
viene con el sistema) y habría que medir ahí.

## Qué le falta a la versión GPUI

Se midió solo lo que las dos hacen igual (la pestaña Buscar). La versión GPUI no tiene:

- las otras 7 pestañas (Grandes, Carpetas, Tipos, Proyectos, Limpieza, Apps, Mapa), que se ven pero no hacen nada;
- marcar, papelera, abrir con Ctrl+↵, elegir o agregar discos, primera vez, avisos de actualización, ayuda `?`,
  toasts y modales;
- barra de desplazamiento, tooltips de la grilla, y redimensionar la ventana desde los bordes (con decoraciones del
  lado del cliente en Wayland hay que implementarlo; el botón de maximizar sí anda).

La versión Tauri que se midió tiene todo eso cargado (el JavaScript de las 8 pestañas son 121 KB), pero en las fases
medidas solo trabaja Buscar. El motor y el índice son los mismos en las dos (unos 20–50 MiB del total). El cursor
de GPUI no parpadea y el de WebKit sí: un repintado chico que en reposo solo hace Tauri.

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
la proporción se repite, una versión GPUI bajaría bastante, pero ojo con la memoria de GPU: GPUI reserva unos
150–175 MiB fijos de búferes de Vulkan por ventana en esta PC, más que todo el PSS de la app. Para la meta de AlphaTerm
habría que medir cuánto de eso depende del tamaño de la ventana y de la GPU. Dos cosas a tener en cuenta:

- la terminal se haría con `alacritty_terminal` (como Zed), y
- **el navegador integrado con marcado no se puede portar**: GPUI no tiene WebView.

Antes de portar habría que decidir qué hacer con ese panel, y medir también en Windows, donde WebView2 se comparte
con el sistema.
