#!/bin/sh
# Records every tape (or the ones named) into demo/out/.
# Needs: brew install vhs, and padd logged in to a provider.
set -e
cd "$(dirname "$0")"
mkdir -p out
./setup.sh
for t in ${@:-*.tape}; do
  echo "Recording $t"
  vhs "$t"
  ./setup.sh >/dev/null   # reset files between takes
done
ls -lh out
