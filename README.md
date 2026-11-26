<p align="center">
  <img src="src-tauri/icons/icon.png" width="96" alt="AlphaDisk logo">
</p>

<h1 align="center">AlphaDisk</h1>

<p align="center">
  Instant file search and disk usage for Windows, in one window.<br>
  Tauri 2 · Rust · SolidJS — version 0.1.2
</p>

<p align="center"><b>English</b> · <a href="README.es.md">Español</a></p>

<p align="center"><b>The interface is in Spanish for now.</b> English and Portuguese are wired into the code but not translated yet.<br>
<sub>The screenshots use demo data (<code>node scripts/screenshots.mjs</code>), not a real disk.</sub></p>

![AlphaDisk: the disk as a grid of colored squares by file type, a search for large videos and its results](docs/screenshots/main.png)

## What it does

AlphaDisk finds any file on your disk as you type, and shows what is filling it. It is the two tools you usually keep open separately, a file finder and a disk usage viewer, sharing one index that stays live while you work.

- **Search as you type** over every file and folder on the disk. Results arrive in milliseconds and can be sorted by match, name, size, date or folder. The search box understands a small language in Spanish:
  - `tipo:video` (or `imagenes`, `documentos`, `desarrollo`, `modelos`, `apps`, `comprimidos`…) and `ext:pdf`;
  - `tamaño:>1gb` or `tamaño:1gb..5gb`, and `fecha:hoy`, `semana`, `mes` or `año`;
  - `en:Desktop` or `en:"C:\Program Files"`, plus `carpetas` / `archivos`;
  - `-word` to leave things out.
- **The grid**: each square is a slice of the disk, colored by file type. It animates while the first index runs. A click on a color (or on the legend) filters by that type.
- **Seven tabs**, each switched with keys 1 to 7:
  - **Buscar**: search.
  - **Grandes**: the largest files.
  - **Carpetas**: folder sizes, drilling down.
  - **Tipos**: space by category and extension.
  - **Proyectos**: code projects with their dependencies and builds (`node_modules`, `target`, `.venv`, `.next`…) and the command that regenerates each one.
  - **Limpieza**: temporary files, browser and tool caches, crash dumps, old downloads and unused dependencies. Nothing comes pre-selected.
  - **Apps**: installed programs with the real size of their folder. «Desinstalar» opens Windows Settings.
- **Safe by design.** Deleting only sends to the Recycle Bin, never permanently. System areas (Windows, Program Files, the user profile's own folders) never go to the Recycle Bin. Opening and showing files never runs as administrator, even when AlphaDisk does.
- **Cloud drives** (Google Drive and similar) can be searched, with a «Drive» tag, and are never counted as disk space.
- **Keyboard first.** <kbd>Enter</kbd> shows the file in Explorer, <kbd>Ctrl</kbd>+<kbd>Enter</kbd> opens it and <kbd>Space</kbd> marks it. <kbd>Del</kbd> sends the marked files to the Recycle Bin. <kbd>/</kbd> filters the tab's list, <kbd>c</kbd> groups (in Grandes), and <kbd>?</kbd> lists every shortcut.

| Largest files | Folders |
| :---: | :---: |
| <img src="docs/screenshots/large.png" width="420" alt="Grandes: the largest files of the disk"> | <img src="docs/screenshots/folders.png" width="420" alt="Carpetas: folder sizes"> |
| **Types** | **Projects** |
| <img src="docs/screenshots/types.png" width="420" alt="Tipos: space by category and extension"> | <img src="docs/screenshots/projects.png" width="420" alt="Proyectos: code projects and their dependencies"> |
| **Cleanup** | **Apps** |
| <img src="docs/screenshots/cleanup.png" width="420" alt="Limpieza: groups of things that can go to the Recycle Bin"> | <img src="docs/screenshots/apps.png" width="420" alt="Apps: installed programs and their size"> |

## How it works

- **As administrator** (Windows asks when the app starts), AlphaDisk reads the NTFS Master File Table straight from the volume, read-only. It then follows the USN change journal, so a new, grown or deleted file shows up within a fraction of a second.
- **Without administrator** (if you say no), it falls back to a parallel folder walk, which takes longer the first time, and follows changes by watching folders.
- **The index lives in memory**: one compact table per disk. It is also saved to disk, so the next start shows your data in under a second and catches up with whatever changed meanwhile.

Measured on the development machine (a 1 TB C: drive with 3.8 million files, as administrator):

| | Result |
| --- | --- |
| Full index of C: | 7.1 s |
| Data on screen when reopening | 0.87 s |
| Search (95th percentile), on a synthetic index of 1.5 million entries | 26 ms |
| A file change shows up | about 0.2 s |

Memory is the open issue. On disks with millions of files, the index takes about 110 bytes per entry (around 510 MB for 4.8 million entries). Shrinking it is the goal of version 0.2. Details: [`docs/es/Verification.md`](docs/es/Verification.md).

## Libraries

| Part | Uses |
| --- | --- |
| Window and backend | [Tauri 2](https://tauri.app) (Rust) on WebView2 |
| UI | [SolidJS](https://www.solidjs.com) 1.9, TypeScript and Vite 8 |
| Index and Windows | windows-sys and windows (MFT, USN journal, Recycle Bin, shell), rayon, notify, winreg, twox-hash |
| Tests | Vitest and `cargo test` |

## Building

Windows 10 and 11 only.

Requirements:

- Node 22
- Stable Rust (MSVC toolchain) and Visual Studio Build Tools with "Desktop development with C++" (see the [Tauri prerequisites](https://tauri.app/start/prerequisites/))
- WebView2 (included with Windows 11)

```powershell
git clone https://github.com/missingus3r/AlphaDisk.git
cd AlphaDisk
npm install
npx tauri dev                  # development, with hot reload
npx tauri build --no-bundle    # builds src-tauri\target\release\alphadisk.exe
```

To cut a release, double-click `build-release.bat` (or run `node scripts/release.mjs --patch`). It bumps the version, commits and tags it, builds, and installs to `%LOCALAPPDATA%\AlphaDisk\versiones\<version>` with a desktop shortcut.

Settings and saved indexes live in `%LOCALAPPDATA%\AlphaDisk`.

Tests: `npx vitest run` and `npx tsc --noEmit`, plus `cargo test` inside `src-tauri`. The live tests read the real C: drive (read-only) and need administrator, so they are opt-in. The exact commands are in [`CLAUDE.md`](CLAUDE.md).

## More documentation (in Spanish)

- [`CLAUDE.md`](CLAUDE.md): status, how to test, and known gotchas.
- [`docs/es/specs/2026-11-24-alphadisk-design.md`](docs/es/specs/2026-11-24-alphadisk-design.md): the design.
- [`docs/es/specs/2026-11-25-alphadisk-plan.md`](docs/es/specs/2026-11-25-alphadisk-plan.md): the implementation plan.
- [`docs/es/Verification.md`](docs/es/Verification.md): measurements against the design's targets.

## License

[MIT](LICENSE).
