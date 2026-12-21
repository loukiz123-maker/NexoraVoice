#!/usr/bin/env bash
set -euo pipefail

# Локальная установка NexoraVoice в ~/.local (не требует root и не трогает пользовательские данные).
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
PREFIX="${HOME}/.local"
BIN_DIR="${PREFIX}/bin"
APP_DIR="${PREFIX}/share/applications"
ICON_DIR="${PREFIX}/share/icons/hicolor"

BIN_SRC="${REPO_ROOT}/target/release/nexoravoice"
if [[ ! -x "${BIN_SRC}" ]]; then
  echo "Ошибка: релизный бинарник не найден (${BIN_SRC})." >&2
  echo "Сначала выполните: cargo build --release --workspace" >&2
  exit 1
fi

install -d "${BIN_DIR}" "${APP_DIR}" "${ICON_DIR}/scalable/apps"
install -m 755 "${BIN_SRC}" "${BIN_DIR}/nexoravoice"
install -m 644 "${SCRIPT_DIR}/nexoravoice.desktop" "${APP_DIR}/nexoravoice.desktop"
# Подставляем полный путь к бинарнику, чтобы ярлык KDE работал,
# даже если ~/.local/bin отсутствует в PATH графической сессии.
BIN_EXEC="${BIN_DIR}/nexoravoice"
if [[ "${BIN_EXEC}" == *" "* ]]; then
  ESCAPED_EXEC="\"${BIN_EXEC//\"/\\\"}\""
else
  ESCAPED_EXEC="${BIN_EXEC}"
fi
python3 - "${APP_DIR}/nexoravoice.desktop" "${ESCAPED_EXEC}" "${BIN_EXEC}" <<'PY'
import sys
desktop_path, escaped_exec, raw_exec = sys.argv[1], sys.argv[2], sys.argv[3]
with open(desktop_path, "r", encoding="utf-8") as f:
    lines = f.read().splitlines()
out = []
has_try_exec = False
for line in lines:
    if line.startswith("Exec="):
        out.append(f"Exec={escaped_exec} %f")
    elif line.startswith("TryExec="):
        out.append(f"TryExec={raw_exec}")
        has_try_exec = True
    else:
        out.append(line)
if not has_try_exec:
    out.append(f"TryExec={raw_exec}")
with open(desktop_path, "w", encoding="utf-8") as f:
    f.write("\n".join(out) + "\n")
PY
install -m 644 "${REPO_ROOT}/assets/icons/nexoravoice.svg" "${ICON_DIR}/scalable/apps/nexoravoice.svg"

for size in 16 32 48 64 128 256 512; do
  SRC="${REPO_ROOT}/assets/icons/hicolor/${size}x${size}/apps/nexoravoice.png"
  if [[ -f "${SRC}" ]]; then
    install -d "${ICON_DIR}/${size}x${size}/apps"
    install -m 644 "${SRC}" "${ICON_DIR}/${size}x${size}/apps/nexoravoice.png"
  fi
done

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "${APP_DIR}" || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "${ICON_DIR}" || true
fi
if command -v kbuildsycoca6 >/dev/null 2>&1; then
  kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
fi

echo "NexoraVoice установлен в ${BIN_DIR}/nexoravoice"
echo "Ярлык KDE добавлен в ${APP_DIR}/nexoravoice.desktop"
echo "Примечание: убедитесь, что ${BIN_DIR} есть в PATH."
echo "Для локального синтеза установите espeak-ng и/или piper-tts (см. README.md)."
