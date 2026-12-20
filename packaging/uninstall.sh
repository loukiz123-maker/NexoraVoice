#!/usr/bin/env bash
set -euo pipefail

# Удаление NexoraVoice из ~/.local.
# Настройки (~/.config/nexoravoice), модели голосов (~/.local/share/piper, ~/.local/share/nexoravoice/voices)
# и сохранённые аудиофайлы НЕ удаляются.
PREFIX="${HOME}/.local"
BIN_PATH="${PREFIX}/bin/nexoravoice"
DESKTOP_PATH="${PREFIX}/share/applications/nexoravoice.desktop"
ICON_DIR="${PREFIX}/share/icons/hicolor"

rm -f "${BIN_PATH}" "${DESKTOP_PATH}" "${ICON_DIR}/scalable/apps/nexoravoice.svg"
for size in 16 32 48 64 128 256 512; do
  rm -f "${ICON_DIR}/${size}x${size}/apps/nexoravoice.png"
done

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "${PREFIX}/share/applications" || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "${ICON_DIR}" || true
fi
if command -v kbuildsycoca6 >/dev/null 2>&1; then
  kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
fi

echo "NexoraVoice удалён."
echo "Пользовательские настройки, модели голосов и сохранённые аудиофайлы сохранены."
