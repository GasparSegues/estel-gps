#!/usr/bin/env bash
# Escriu la versió completa d'Estel GPS segons Cargo.toml i l'estat de git:
#
#   0.2.0                 codi net, i l'etiqueta v0.2.0 no existeix o apunta a aquest commit
#   0.2.0+g1a2b3c4        commit posterior a l'etiqueta v0.2.0 (cal pujar la versió abans de publicar)
#   0.2.0+g1a2b3c4.dirty  hi ha canvis sense commit
#
# Amb --release, s'atura amb un error si la versió no es pot publicar tal com està.
set -euo pipefail

cd "$(dirname "$0")/.."
release=false
[ "${1:-}" = "--release" ] && release=true

base="$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)"
[ -n "$base" ] || { echo "No s'ha trobat la versió a Cargo.toml" >&2; exit 1; }

if ! git rev-parse --git-dir >/dev/null 2>&1; then
  $release && { echo "Per publicar cal un repositori git" >&2; exit 1; }
  echo "$base"
  exit 0
fi

commit="$(git rev-parse --short=7 HEAD)"
dirty=false
[ -n "$(git status --porcelain)" ] && dirty=true
tag_commit="$(git rev-list -n1 "v$base" 2>/dev/null || true)"
head_commit="$(git rev-parse HEAD)"

problem=""
if $dirty; then
  problem="hi ha canvis sense commit"
elif [ -n "$tag_commit" ] && [ "$tag_commit" != "$head_commit" ]; then
  problem="la versió $base ja està publicada (v$base) i el codi ha canviat: puja la versió a Cargo.toml"
fi

if [ -z "$problem" ]; then
  echo "$base"
  exit 0
fi

if $release; then
  echo "No es pot generar una versió per publicar: $problem." >&2
  exit 1
fi
echo "Avís: $problem; la versió serà de desenvolupament." >&2
suffix="+g$commit"
$dirty && suffix="$suffix.dirty"
echo "$base$suffix"
