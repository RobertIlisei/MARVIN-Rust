#!/bin/sh
# Draws the brain's pictures for the README into docs/assets/brain/.
#
#   scripts/render-brain/render.sh            every picture
#   scripts/render-brain/render.sh thinking   only the names that match
#
# Needs a Mac with Metal, swiftc (Xcode) and webp's cwebp and webpmux
# (`brew install webp`). It compiles the app's own shader, simulation, profiles
# and colours with main.swift, so run it again when one of them changes. Every
# run starts from a new random field: the frames differ, the look does not.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$root/docs/assets/brain"
only=${1:-}
work=$(mktemp -d "${TMPDIR:-/tmp}/render-brain.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"

app="$root/macos/MARVIN"
swiftc -O -j 1 -o "$work/render-brain" \
  "$app/BrainShaders.swift" "$app/BrainProfile.swift" "$app/BrainGPUSimulation.swift" \
  "$root/macos/MARVINLogic/UIStandard.swift" "$here/main.swift"

# clip <name> <frames a second> <quality> <still frame> <options for main.swift>
clip() {
  name=$1 fps=$2 quality=$3 still=$4
  shift 4
  case "$name" in *"$only"*) ;; *) return 0 ;; esac
  frames="$work/$name"
  "$work/render-brain" --out "$frames" --fps "$fps" "$@"
  # Every pixel changes in every frame, so each frame is stored whole.
  ls "$frames"/*.png | sed 's/\.png$//' |
    xargs -P 2 -I % cwebp -quiet -m 6 -q "$quality" %.png -o %.webp
  list="$frames/list" n=0
  : > "$list"
  for webp in "$frames"/*.webp; do
    ms=$(( (n + 1) * 1000 / fps - n * 1000 / fps ))
    printf -- '-frame %s +%s+0+0+0-b ' "$webp" "$ms" >> "$list"
    n=$((n + 1))
  done
  # shellcheck disable=SC2046
  webpmux $(cat "$list") -loop 0 -o "$out/$name.webp"
  cwebp -quiet -m 6 -q 75 "$frames/$still.png" -o "$out/$name-still.webp"
}

# Below quality 60 the panel gets stains that show on GitHub's dark page.
# 20 seconds first: a dot lives up to 13, so by then their ages are mixed.
clip brain 30 60 0280 --side 540 --crop 500 --settle 20 --caption 1.25 --radius 16 \
  --script idle:2.2,thinking:2.6,tool:2.4,writing:2.6,idle:2.2

for state in idle thinking tool writing error; do
  clip "state-$state" 30 60 0020 --side 320 --crop 296 --settle 20 --radius 24 --above 14 \
    --script "$state:2.4"
done
ls -l "$out" | awk 'NR > 1 {print $5, $9}'
