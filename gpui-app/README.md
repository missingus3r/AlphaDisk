# AlphaDisk con GPUI (rama `gpui`)

La pantalla de Buscar de AlphaDisk dibujada con [GPUI](https://crates.io/crates/gpui) sobre el mismo motor
(`../src-tauri`, sin Tauri), para medir RAM, CPU y tamaño contra la app Tauri. Diseño y plan en
`docs/es/specs/2026-12-04-alphadisk-gpui-*.md`.

## Compilar

- Paquetes del sistema (una vez, pide sudo): `bash scripts/linux-gpui-deps.sh`.
- `PATH="$HOME/.cargo/bin:$PATH" CARGO_BUILD_JOBS=2 cargo build --release` → `target/release/alphadisk-gpui`.
- Logs de gpui/blade: `cargo build --release --features debug-log` y `RUST_LOG=info`.

## Versión de GPUI

`gpui` 0.2.2 de crates.io (la última publicada). Anda en esta PC (Ubuntu 26.04, GNOME Wayland, Intel) con un
parche: arrastra `xattr` 0.2.3, que no compila con el `libc` actual (`ENOATTR` ya no existe en Linux). La copia en
`patches/xattr-0.2.3` solo lo cambia por `ENODATA`, que es el mismo número (`[patch.crates-io]` en `Cargo.toml`).

## Capturas de la ventana

En Wayland no hay captura sin diálogo, y en Xvfb (Vulkan por software, lavapipe) la ventana sale negra. Lo que anda:
abrirla por **Xwayland** con la GPU real y capturar solo esa ventana.

```sh
env -u WAYLAND_DISPLAY DISPLAY=:0 target/release/alphadisk-gpui &
# La ventana mide el doble (pantalla con escala 2): buscarla por tamaño.
W=$(DISPLAY=:0 xwininfo -root -tree | awk '/2400x1560/{print $1; exit}')
DISPLAY=:0 xwd -id "$W" -silent | convert xwd:- -alpha off -resize 50% captura.png
```

Para medir se usa siempre Wayland nativo (sin tocar `WAYLAND_DISPLAY`), igual que la app Tauri.
