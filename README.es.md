<p align="center">
  <img src="src-tauri/icons/icon.png" width="96" alt="Logo de AlphaDisk">
</p>

<h1 align="center">AlphaDisk</h1>

<p align="center">
  Búsqueda de archivos instantánea y uso de disco para Windows y Linux, en una sola ventana.<br>
  Tauri 2 · Rust · SolidJS — versión 0.2.1
</p>

<p align="center"><a href="README.md">English</a> · <b>Español</b></p>

<p align="center"><b>Por ahora la interfaz está en español.</b> El inglés y el portugués ya tienen lugar en el código, pero falta traducirlos.<br>
<sub>Las capturas usan datos de ejemplo (<code>node scripts/screenshots.mjs</code>), no un disco real.</sub></p>

![AlphaDisk al abrir: cada disco en grande con lo usado y lo libre, la grilla de cuadrados de colores por tipo de archivo y los 100 archivos más grandes](docs/screenshots/home.png)

## Qué hace

AlphaDisk encuentra cualquier archivo del disco mientras escribís, y muestra qué lo está llenando. Son las dos herramientas que se suelen tener abiertas por separado, un buscador de archivos y un visor de uso de disco, compartiendo un índice que se mantiene al día mientras trabajás.

- **Todos los discos de un vistazo.** Buscar abre con cada disco local en grande, y la suma de todos: total, usado, libre y el porcentaje libre, en verde desde 25 %, amarillo desde 10 % y rojo por debajo. Abajo, los 100 archivos más grandes de todos los discos, listos para mostrar o mandar a la papelera.
- **Búsqueda mientras escribís** sobre todos los archivos y carpetas del disco. Los resultados llegan en milisegundos y se pueden ordenar por coincidencia, nombre, tamaño, fecha o carpeta. El buscador entiende un pequeño lenguaje:
  - `tipo:video` (o `imagenes`, `documentos`, `desarrollo`, `modelos`, `apps`, `comprimidos`…) y `ext:pdf`;
  - `tamaño:>1gb` o `tamaño:1gb..5gb`, y `fecha:hoy`, `semana`, `mes` o `año`;
  - `en:Desktop` o `en:"C:\Program Files"`, además de `carpetas` / `archivos`;
  - `-palabra` para dejar cosas afuera.
- **La grilla**: cada cuadrado es un pedazo del disco, con el color de su tipo de archivo. Se anima mientras corre el primer índice. Un clic en un color (o en la leyenda) filtra por ese tipo.
- **Ocho pestañas**, cada una con su tecla del 1 al 8:
  - **Buscar**: la búsqueda.
  - **Grandes**: los archivos más grandes.
  - **Carpetas**: lo que pesa cada carpeta, entrando de a una.
  - **Tipos**: el espacio por categoría y extensión.
  - **Proyectos**: proyectos de código con sus dependencias y builds (`node_modules`, `target`, `.venv`, `.next`…) y el comando que regenera cada uno.
  - **Limpieza**: temporales, cachés de navegadores y herramientas, volcados de errores, descargas viejas y dependencias sin uso. No viene nada marcado.
  - **Apps**: los programas instalados con el tamaño real de su carpeta. «Desinstalar» abre Configuración de Windows.
  - **Mapa**: el disco como bloques anidados, cada uno del tamaño de lo que ocupa, con los colores de la grilla (como WizTree, pero plano). Un clic entra en una carpeta, <kbd>Retroceso</kbd> o <kbd>Esc</kbd> suben, y un archivo se puede mostrar o mandar a la papelera.
- **Seguro por diseño.** Borrar solo manda a la papelera, nunca borra para siempre. Las zonas del sistema (Windows, Program Files, las carpetas propias del perfil) nunca van a la papelera. Abrir y mostrar archivos nunca corre como administrador, aunque AlphaDisk sí.
- **Unidades en la nube** (Google Drive y parecidas): se pueden buscar, con la etiqueta «Drive», y nunca se cuentan como espacio del disco.
- **Pensado para el teclado.** <kbd>Enter</kbd> muestra el archivo en el Explorador, <kbd>Ctrl</kbd>+<kbd>Enter</kbd> lo abre y <kbd>Espacio</kbd> lo marca. <kbd>Supr</kbd> manda lo marcado a la papelera. <kbd>/</kbd> filtra la lista de la pestaña, <kbd>c</kbd> agrupa (en Grandes) y <kbd>?</kbd> muestra todos los atajos.

| Buscar | Mapa |
| :---: | :---: |
| <img src="docs/screenshots/main.png" width="420" alt="Buscar: una búsqueda de videos grandes y sus resultados"> | <img src="docs/screenshots/map.png" width="420" alt="Mapa: el disco como bloques anidados por tamaño"> |
| **Archivos grandes** | **Carpetas** |
| <img src="docs/screenshots/large.png" width="420" alt="Grandes: los archivos más grandes del disco"> | <img src="docs/screenshots/folders.png" width="420" alt="Carpetas: lo que pesa cada carpeta"> |
| **Tipos** | **Proyectos** |
| <img src="docs/screenshots/types.png" width="420" alt="Tipos: el espacio por categoría y extensión"> | <img src="docs/screenshots/projects.png" width="420" alt="Proyectos: proyectos de código y sus dependencias"> |
| **Limpieza** | **Apps** |
| <img src="docs/screenshots/cleanup.png" width="420" alt="Limpieza: grupos de cosas que pueden ir a la papelera"> | <img src="docs/screenshots/apps.png" width="420" alt="Apps: los programas instalados y su tamaño"> |

## Cómo funciona

- **Como administrador** (Windows lo pregunta al abrir la app), AlphaDisk lee la tabla maestra de archivos (MFT) de NTFS directo del disco, en modo de solo lectura. Después sigue el diario de cambios USN, así que un archivo nuevo, más grande o borrado aparece en una fracción de segundo.
- **Sin administrador** (si decís que no), recorre las carpetas en paralelo, lo que tarda más la primera vez, y sigue los cambios vigilando las carpetas.
- **El índice vive en memoria**: una tabla compacta por disco. También se guarda en el disco, así que al volver a abrir muestra tus datos en menos de un segundo y después se pone al día con lo que cambió mientras tanto.

Medido en la máquina de desarrollo (un disco C: de 1 TB con 3,7 millones de archivos, como administrador):

| | Resultado |
| --- | --- |
| Índice completo de C: | 6,6 s |
| Datos en pantalla al volver a abrir | 0,60 s |
| Búsqueda (percentil 95) | 3–27 ms las búsquedas comunes; 162 ms «e», que encuentra 3,2 millones de archivos |
| Un cambio en un archivo aparece | unos 0,2 s |

El índice ocupa unos 69 bytes por entrada: 312 MB para los 4,75 millones de entradas de ese C: (en la versión 0.1 eran 495 MB). Detalles en [`docs/es/Verification.md`](docs/es/Verification.md).

En Linux cada disco se recorre con tu propio usuario (sin root ni lecturas crudas del disco): el recorrido va en paralelo, nunca se mete en otro disco montado, e inotify sigue los cambios. Medido en una notebook con Linux con la versión 0.1.3 (Ubuntu 26.04, NVMe, `/` con 316.000 archivos, build release):

| | Resultado |
| --- | --- |
| Índice completo de `/` | 0,56 s |
| Datos en pantalla al volver a abrir | 36 ms |
| Búsqueda (percentil 95) | 25 ms |
| Un cambio en un archivo aparece | unos 0,2 s |
| Memoria después de indexar | 49 MB |

## Bibliotecas

| Parte | Usa |
| --- | --- |
| Ventana y backend | [Tauri 2](https://tauri.app) (Rust) sobre WebView2 |
| Interfaz | [SolidJS](https://www.solidjs.com) 1.9, TypeScript y Vite 8 |
| Índice y Windows | windows-sys y windows (MFT, diario USN, papelera, shell), rayon, winreg, twox-hash |
| Linux | WebKitGTK, GIO (abrir, mostrar en Archivos, la papelera), libc (inotify, `lstat`, prioridad de E/S) |
| Tests | Vitest y `cargo test` |

## Compilar

Windows 10 y 11, y Linux (probado en Ubuntu 26.04 con GNOME).

Requisitos en Windows:

- Node 22
- Rust estable (toolchain MSVC) y Visual Studio Build Tools con "Desarrollo para el escritorio con C++" (ver los [requisitos de Tauri](https://tauri.app/start/prerequisites/))
- WebView2 (viene con Windows 11)

```powershell
git clone https://github.com/missingus3r/AlphaDisk.git
cd AlphaDisk
npm install
npx tauri dev                  # desarrollo, con recarga en caliente
npx tauri build --no-bundle    # genera src-tauri\target\release\alphadisk.exe
```

Requisitos en Linux: Node 22, Rust estable (rustup) y los [paquetes del sistema de Tauri](https://tauri.app/start/prerequisites/#linux) (`libwebkit2gtk-4.1-dev`, `build-essential`, `libssl-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`). Sirven los mismos `npm install` y `npx tauri dev` / `npx tauri build --no-bundle`; el binario es `src-tauri/target/release/alphadisk`.

Para sacar una versión, doble clic en `build-release.bat` (o `node scripts/release.mjs --patch`). Sube el número de versión, hace el commit y el tag, compila e instala en `%LOCALAPPDATA%\AlphaDisk\versiones\<versión>` con un acceso directo en el escritorio. Después publica la versión en [app-versions](https://github.com/missingus3r/app-versions), y la otra PC del autor se actualiza sola la próxima vez que abre AlphaDisk (hace falta app-versions configurado; ver su README).

En Linux, `./build-release.sh` hace lo mismo: instala en `~/.local/share/AlphaDisk/versiones/<versión>` con una entrada en el menú de aplicaciones y un lanzador «AlphaDisk <versión>» en el escritorio.

La configuración y los índices guardados están en `%LOCALAPPDATA%\AlphaDisk` en Windows y en `~/.local/share/AlphaDisk` en Linux.

Qué cambia en Linux: los volúmenes son los discos montados (`/`, `/home`, un disco USB en `/media`…) en vez de letras, y la primera vez viene elegido `/`. Abrir usa la aplicación de cada archivo, Enter lo muestra seleccionado en Archivos y Supr lo manda a la papelera del escritorio; nunca se borra nada para siempre. Están protegidas las carpetas del sistema (`/usr`, `/etc`, `/var`…), los programas de `/opt` y `/snap`, la papelera y tus carpetas personales. Apps muestra los paquetes de apt que tienen entrada en el menú, los snaps y los flatpaks; «Desinstalar» abre App Center. Si inotify no puede vigilar todas las carpetas (el límite `fs.inotify.max_user_watches`), el disco se vuelve a recorrer cada 15 minutos.

Tests: `npx vitest run` y `npx tsc --noEmit`, y `cargo test` dentro de `src-tauri`. Los tests en vivo leen el disco C: real (solo lectura) y necesitan administrador, por eso hay que pedirlos aparte. En Linux, el test en vivo es `cargo test --release --test live_linux -- --ignored --nocapture`. Los comandos exactos están en [`CLAUDE.md`](CLAUDE.md).

## Más documentación

- [`CLAUDE.md`](CLAUDE.md): estado, cómo probar y problemas conocidos.
- [`docs/es/specs/2026-11-24-alphadisk-design.md`](docs/es/specs/2026-11-24-alphadisk-design.md): el diseño.
- [`docs/es/specs/2026-11-25-alphadisk-plan.md`](docs/es/specs/2026-11-25-alphadisk-plan.md): el plan de implementación.
- [`docs/es/specs/2026-11-26-alphadisk-0.2.1-design.md`](docs/es/specs/2026-11-26-alphadisk-0.2.1-design.md): discos en grande, el top 100 y el Mapa.
- [`docs/es/Verification.md`](docs/es/Verification.md): las mediciones contra las metas del diseño.

## Licencia

[MIT](LICENSE).
