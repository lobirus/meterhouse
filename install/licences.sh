#!/bin/sh
# Prints the licences of everything that ends up inside the program. They have to come with it.
set -eu
cd "$(dirname "$0")/.."

show() { # NAME LICENCE FOLDER
    printf '\n\n======== %s (%s)\n' "$1" "$2"
    find "$3" -maxdepth 1 -type f \( -iname 'licen[sc]e*' -o -iname 'copying*' -o -iname 'notice*' \) -exec cat {} +
}

echo "Meterhouse is under the Apache License 2.0, in LICENSE. It includes these projects:"
cargo metadata --locked --format-version 1 --filter-platform x86_64-unknown-linux-gnu --filter-platform aarch64-apple-darwin | jq -r '.packages[] | select(.source) | [.name + " " + .version, .license // "see below", .manifest_path] | @tsv' |
    while IFS="$(printf '\t')" read -r name licence manifest; do show "$name" "$licence" "$(dirname "$manifest")"; done
for package in $(jq -r '.dependencies | keys[]' web/package.json); do
    folder=web/node_modules/$package
    show "$package $(jq -r .version "$folder/package.json")" "$(jq -r .license "$folder/package.json")" "$folder"
done
