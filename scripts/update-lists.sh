#!/bin/sh
# Refreshes lists/ from upstream. Run from the repo root, then rebuild.
# Downloads are data only: the uBlock Origin source is read as text by
# build_scriptlets.py and never executed.
set -eu
cd "$(dirname "$0")/../lists"

get() { curl -sSfL "$1" -o "$2.tmp" && mv "$2.tmp" "$2" && echo "$2"; }

get https://easylist.to/easylist/easylist.txt easylist.txt
get https://easylist.to/easylist/easyprivacy.txt easyprivacy.txt
get https://secure.fanboy.co.nz/fanboy-cookiemonster.txt easylist-cookie.txt
for f in filters badware privacy quick-fixes unbreak; do
  get "https://ublockorigin.github.io/uAssets/filters/$f.txt" "ubo-$f.txt"
done
get https://ublockorigin.github.io/uAssets/filters/annoyances-cookies.txt ubo-cookie-notices.txt

# Scriptlets: from the latest uBlock Origin release.
tag=$(curl -sSf https://api.github.com/repos/gorhill/uBlock/releases/latest \
  | sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p')
work=$(mktemp -d)
curl -sSfL "https://github.com/gorhill/uBlock/archive/refs/tags/$tag.tar.gz" \
  | tar xz -C "$work" --wildcards "uBlock-$tag/src/js/*.js" "uBlock-$tag/src/js/resources/*.js"
python -I ../scripts/build_scriptlets.py "$work/uBlock-$tag" ubo-scriptlets.json
rm -rf "$work"
echo "uBlock Origin $tag"
