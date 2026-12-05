#!/usr/bin/env bash
# System packages the GPUI build of AlphaDisk needs on Ubuntu (gpui-app/), plus the tools to take screenshots of
# its window under Xvfb. Run it in a terminal: it asks for the sudo password.
#   bash scripts/linux-gpui-deps.sh [log file]
set -e
LOG="${1:-/tmp/alphadisk-gpui-deps.log}"
exec > >(tee "$LOG") 2>&1
echo "Instalando paquetes para compilar AlphaDisk con GPUI…"
sudo apt-get update
sudo apt-get install -y libxkbcommon-x11-dev libvulkan-dev libwayland-dev libxcb1-dev libfontconfig-dev \
  libfreetype-dev libxkbcommon-dev x11-apps imagemagick
echo
echo "LISTO: paquetes instalados."
read -r -p "Enter para cerrar esta ventana…"
