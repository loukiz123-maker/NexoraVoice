#!/usr/bin/env bash
set -euo pipefail

PREFIX="${HOME}/.local"
BIN_DIR="${PREFIX}/bin"
DATA_HOME="${XDG_DATA_HOME:-${PREFIX}/share}"
APPS_DIR="${DATA_HOME}/applications"
ICONS_DIR="${DATA_HOME}/icons/hicolor"
MIME_DIR="${DATA_HOME}/mime"

echo "Удаление программы NexoraShot (проекты, изображения и настройки НЕ удаляются)..."

rm -f "${BIN_DIR}/nexorashot"
rm -f "${APPS_DIR}/nexorashot.desktop"
rm -f "${MIME_DIR}/packages/nexorashot-mime.xml"
rm -f "${ICONS_DIR}/scalable/apps/nexorashot.svg"

for size in 16 32 48 64 128 256 512; do
  rm -f "${ICONS_DIR}/${size}x${size}/apps/nexorashot.png"
done

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "${APPS_DIR}" || true
fi
if command -v update-mime-database >/dev/null 2>&1; then
  update-mime-database "${MIME_DIR}" || true
fi
if command -v kbuildsycoca6 >/dev/null 2>&1; then
  kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
fi

echo "Программа удалена."
echo "Сохранены без изменений:"
echo "  - Настройки: ${XDG_CONFIG_HOME:-${HOME}/.config}/nexorashot"
echo "  - Резервные копии: ${DATA_HOME}/nexorashot"
echo "  - Все ваши проекты (.nxshot) и экспортированные изображения"
