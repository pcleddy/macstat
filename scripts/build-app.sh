#!/bin/sh
set -eu

script_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
project_dir=$(CDPATH= cd -- "$script_dir/.." && pwd)
app_dir="$project_dir/target/release/macstat.app"

cd "$project_dir"
cargo build --release --bin macstat-gui
mkdir -p "$app_dir/Contents/MacOS"
install -m 755 "$project_dir/target/release/macstat-gui" "$app_dir/Contents/MacOS/macstat-gui"
install -m 644 "$project_dir/packaging/Info.plist" "$app_dir/Contents/Info.plist"

printf '%s\n' "Built $app_dir"
