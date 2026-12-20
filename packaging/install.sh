#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
PREFIX="${HOME}/.local"
BIN_DIR="${PREFIX}/bin"
APPS_DIR="${XDG_DATA_HOME:-${PREFIX}/share}/applications"
ICONS_DIR="${XDG_DATA_HOME:-${PREFIX}/share}/icons/hicolor"
MIME_DIR="${XDG_DATA_HOME:-${PREFIX}/share}/mime"

BIN_SRC="${ROOT_DIR}/target/release/nexorashot"
if [[ ! -x "${BIN_SRC}" ]]; then
  echo "Бинарный файл не найден: ${BIN_SRC}"
  echo "Сначала выполните сборку: cargo build --release"
  exit 1
fi

echo "Установка NexoraShot в ${PREFIX} (без удаления пользовательских данных)..."
mkdir -p "${BIN_DIR}" "${APPS_DIR}" "${MIME_DIR}/packages"

install -m 0755 "${BIN_SRC}" "${BIN_DIR}/nexorashot"
install -m 0644 "${SCRIPT_DIR}/nexorashot.desktop" "${APPS_DIR}/nexorashot.desktop"
install -m 0644 "${SCRIPT_DIR}/nexorashot-mime.xml" "${MIME_DIR}/packages/nexorashot-mime.xml"

for size in 16 32 48 64 128 256 512; do
  mkdir -p "${ICONS_DIR}/${size}x${size}/apps"
  install -m 0644 \
    "${ROOT_DIR}/assets/icons/hicolor/${size}x${size}/apps/nexorashot.png" \
    "${ICONS_DIR}/${size}x${size}/apps/nexorashot.png"
done

mkdir -p "${ICONS_DIR}/scalable/apps"
install -m 0644 "${ROOT_DIR}/assets/icons/nexorashot.svg" "${ICONS_DIR}/scalable/apps/nexorashot.svg"

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "${APPS_DIR}" || true
fi
if command -v update-mime-database >/dev/null 2>&1; then
  update-mime-database "${MIME_DIR}" || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "${ICONS_DIR}" >/dev/null 2>&1 || true
fi
if command -v kbuildsycoca6 >/dev/null 2>&1; then
  kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
fi

echo "Готово!"
echo "Убедитесь, что ${BIN_DIR} добавлен в PATH."
echo "Настройки (~/.config/nexorashot), резервные копии (~/.local/share/nexorashot) и проекты не затрагиваются при обновлении."
