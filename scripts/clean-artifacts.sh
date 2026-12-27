#!/usr/bin/env bash
#
# clean-artifacts.sh — убрать из дерева результаты сборки, черновики и мусор
# ОС, либо собрать лёгкий архив для бэкапа: только исходники и то, без чего не
# собрать программу.
#
# ХРАНИТСЯ (не трогаем):
#   - весь код, Cargo.toml/Cargo.lock, packaging/, scripts/, документация;
#   - готовые пакеты target/*.deb: их держат для проверки и установки;
#   - .git, .claude и всё остальное, что не перечислено ниже.
#
# УДАЛЯЕТСЯ по --force (пересоберётся само):
#   - target/ (обычно несколько гигабайт) — КРОМЕ target/*.deb;
#   - содержимое tmp/ ЦЕЛИКОМ (сама папка остаётся): это черновики. Каталог,
#     в котором что-то смонтировано, не трогается;
#   - мусор ОС и редактора (*Zone.Identifier, .DS_Store, *.swp, *.orig, *.rs.bk).
#
# Настройки программы (~/.config/lhm) и её журналы (~/.local/state/lhm) лежат
# вне репозитория, скрипт их не касается.
#
# Использование:
#   scripts/clean-artifacts.sh                  # ПРОБНЫЙ ПРОГОН — что уйдёт и сколько это
#   scripts/clean-artifacts.sh --force          # собственно удалить
#   scripts/clean-artifacts.sh --archive [OUT]  # собрать лёгкий .tar.gz (ничего не удаляя)
#                                               # по умолчанию — в ТЕКУЩИЙ каталог
#   scripts/clean-artifacts.sh --archive --with-git [OUT]   # ...вместе с историей .git
#   scripts/clean-artifacts.sh --help
#
set -euo pipefail

INVOKE_DIR="$(pwd)"          # откуда запустили — туда и ляжет архив
# Абсолютный путь запомнить ДО перехода в корень: --help читает справку из
# собственного текста, а относительный $0 после cd уже никуда не ведёт.
SELF="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/$(basename "${BASH_SOURCE[0]}")"
ROOT="$(cd "$(dirname "$SELF")/.." && pwd)"
BASE="$(basename "$ROOT")"
cd "$ROOT"

# Удалять можно только в своём репозитории, а не там, куда скрипт скопировали.
if [ ! -f crates/lhm/Cargo.toml ]; then
  echo "$ROOT не похож на репозиторий LHM (нет crates/lhm/Cargo.toml)" >&2
  exit 1
fi

# Мусор ОС и редактора (ищется по всему дереву, кроме .git, target и tmp).
JUNK_GLOBS=(".DS_Store" "Thumbs.db" "*Zone.Identifier" "*.swp" "*.swo" "*.orig" "*.rej" "*~" "*.rs.bk" "*.pyc")

usage() { sed -n '2,/^set -euo/p' "$SELF" | grep '^#' | sed 's/^# \{0,1\}//'; }
kb_of() { du -skxc -- "$@" 2>/dev/null | tail -n 1 | cut -f1; }
size() {
  if   [ "$1" -ge 1048576 ]; then awk -v k="$1" 'BEGIN { printf "%.1f ГБ", k / 1048576 }'
  elif [ "$1" -ge 1024 ];    then printf '%s МБ' "$(( $1 / 1024 ))"
  else                            printf '%s КБ' "$1"
  fi
}
# Ширину задаём сами: printf считает байты, а не буквы кириллицы.
note() { local pad=$(( 9 - ${#1} )); printf '  %s%*s %s\n' "$1" "$(( pad > 0 ? pad : 0 ))" "" "$2"; }

# ── разбор аргументов ──────────────────────────────────────────────────────
MODE="dry"          # dry | force | archive
WITH_GIT=0
OUT=""
while [ $# -gt 0 ]; do
  case "$1" in
    --force|-f)   NEW="force" ;;
    --archive|-a) NEW="archive" ;;
    --with-git)   WITH_GIT=1; NEW="" ;;
    -h|--help)    usage; exit 0 ;;
    -*)           echo "неизвестный ключ: $1 (см. --help)" >&2; exit 2 ;;
    *)            [ -z "$OUT" ] || { echo "лишний аргумент: $1" >&2; exit 2; }
                  OUT="$1"; NEW="" ;;   # позиционный → путь архива
  esac
  if [ -n "$NEW" ]; then
    if [ "$MODE" != "dry" ] && [ "$MODE" != "$NEW" ]; then
      echo "--force и --archive вместе не используются" >&2; exit 2
    fi
    MODE="$NEW"
  fi
  shift
done
if [ "$MODE" != "archive" ] && { [ -n "$OUT" ] || [ "$WITH_GIT" -eq 1 ]; }; then
  echo "путь и --with-git имеют смысл только вместе с --archive" >&2
  exit 2
fi

# ── режим архива ───────────────────────────────────────────────────────────
if [ "$MODE" = "archive" ]; then
  if [ -z "$OUT" ]; then
    OUT="$INVOKE_DIR/${BASE}-backup-$(date +%Y%m%d-%H%M%S).tar.gz"
  elif [ "${OUT#/}" = "$OUT" ]; then
    OUT="$INVOKE_DIR/$OUT"                # относительный — от каталога запуска
  fi
  [ -d "$OUT" ] && OUT="${OUT%/}/${BASE}-backup-$(date +%Y%m%d-%H%M%S).tar.gz"
  if [ -e "$OUT" ]; then
    echo "уже существует, не перезаписываю: $OUT" >&2
    exit 1
  fi

  # Пути с корнем привязаны к началу, шаблоны мусора действуют на всё дерево.
  # *.tar.gz — чтобы не паковать архив в самого себя и не тащить старые.
  excludes=(--anchored --exclude="$BASE/target" --exclude="$BASE/tmp")
  if [ "$WITH_GIT" -eq 0 ]; then excludes+=(--exclude="$BASE/.git"); fi
  excludes+=(--no-anchored --exclude='*.tar.gz')
  for g in "${JUNK_GLOBS[@]}"; do excludes+=(--exclude="$g"); done

  echo "Собираю архив:"
  echo "  -> $OUT"
  if [ "$WITH_GIT" -eq 0 ]; then
    echo "  (история .git не входит — нужна, добавьте --with-git)"
  fi
  # Недописанный архив хуже никакого: на месте он появляется только целиком.
  part="$OUT.part"
  trap 'rm -f -- "$part"' EXIT
  tar -C "$(dirname "$ROOT")" -czf "$part" "${excludes[@]}" --exclude='*.tar.gz.part' "$BASE"
  mv -- "$part" "$OUT"
  echo "Готово. Размер архива: $(size "$(kb_of "$OUT")")"
  exit 0
fi

# ── чистка / пробный прогон ────────────────────────────────────────────────
total_kb=0
found=0
left=0

# Смонтировано ли что-то в каталоге или под ним? rm -rf прошёл бы по чужим
# данным. Не смогли спросить — считаем, что смонтировано.
mounted_below() {
  local dir
  dir="$(cd "$1" && pwd -P)" || return 0
  [ -r /proc/mounts ] || return 0
  awk -v d="$dir" '{ gsub(/\\040/, " ", $2); if ($2 == d || index($2, d "/") == 1) f = 1 } END { exit !f }' /proc/mounts
}

# remove <что показать> <путь>... — посчитать и, по --force, удалить.
remove() {
  local label="$1" kb e
  shift
  kb="$(kb_of "$@")"
  found=1
  total_kb=$(( total_kb + kb ))
  note "$(size "$kb")" "$label"
  for e in "$@"; do
    if [ -d "$e" ] && [ ! -L "$e" ] && mounted_below "$e"; then
      note "" "$e — в нём что-то смонтировано, остаётся"
    elif [ "$MODE" = "force" ]; then
      rm -rf --one-file-system -- "$e" || left=1
    fi
  done
}

echo "Артефакты под $ROOT:"
shopt -s nullglob dotglob
for d in target tmp; do
  # Ссылку на каталог в другом месте не разбираем: там может быть не наше.
  if [ -L "$d" ]; then
    note "" "$d — символическая ссылка, не трогаю"
    continue
  fi
  entries=()
  packages=()
  for e in "$d"/*; do
    case "$e" in
      target/*.deb) packages+=("$e") ;;
      *)            entries+=("$e") ;;
    esac
  done
  if [ ${#entries[@]} -gt 0 ]; then
    if [ "$d" = "target" ]; then label="target/ (сборка)"; else label="tmp/ (черновики, ${#entries[@]} шт.)"; fi
    remove "$label" "${entries[@]}"
  fi
  if [ ${#packages[@]} -gt 0 ]; then
    note "" "остаются готовые пакеты ($(size "$(kb_of "${packages[@]}")")):"
    for p in "${packages[@]}"; do note "" "  $p"; done
  fi
done
shopt -u nullglob dotglob

junk_args=()
for g in "${JUNK_GLOBS[@]}"; do junk_args+=(-o -name "$g"); done
junk=()
while IFS= read -r -d '' f; do junk+=("$f"); done < <(
  find . \( -path ./.git -o -path ./target -o -path ./tmp \) -prune \
       -o -type f \( "${junk_args[@]:1}" \) -print0
)
if [ ${#junk[@]} -gt 0 ]; then
  remove "мусор ОС и редактора (${#junk[@]} шт.):" "${junk[@]}"
  for f in "${junk[@]}"; do note "" "  ${f#./}"; done
fi

if [ "$found" -eq 0 ]; then
  echo "  (чисто — удалять нечего)"
  exit 0
fi

# Автозапуск мог быть включён из сборки, а не из установленного пакета.
autostart="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/lhm.desktop"
if [ -f "$autostart" ] && grep -qF "$ROOT/target/" "$autostart"; then
  echo
  echo "Внимание: автозапуск ссылается на программу из target/ ($autostart)."
  echo "  После чистки она не запустится при входе; включите автозапуск заново"
  echo "  из установленной программы."
fi

echo
if [ "$MODE" = "force" ]; then
  if [ "$left" -eq 1 ]; then
    echo "Удалено не всё — причины выше." >&2
    exit 1
  fi
  echo "Удалено: ~$(size "$total_kb"). Вернуть сборку: cargo build --release"
else
  echo "Освободится: ~$(size "$total_kb")"
  echo "Это был ПРОБНЫЙ ПРОГОН — ничего не удалено."
  echo "  удалить:             scripts/clean-artifacts.sh --force"
  echo "  вместо этого архив:  scripts/clean-artifacts.sh --archive"
fi
