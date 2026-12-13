#!/usr/bin/env bash
# Linux: ядро, миграции, расчёты, типы и сборка. Окно проверяет check-windows-ui.ps1.
set -euo pipefail
cd "$(dirname "$0")/.."
if (( $# )); then
  echo 'Для проверки окна на Windows 11 x64 используйте npm run check:e2e.' >&2
  exit 2
fi

step() { printf '\n\033[1;34m▶ %s\033[0m\n' "$1"; }

step "Rust: формат";            cargo fmt --all -- --check
step "Rust: clippy";            cargo clippy --workspace --all-targets --quiet -- -D warnings
step "Rust: тесты ядра";        cargo test --workspace --quiet
step "Расчёты";                 npm run test:calculations
step "Типы и сборка";           npm run build

printf '\n\033[1;32m✓ Все проверки пройдены\033[0m\n'
