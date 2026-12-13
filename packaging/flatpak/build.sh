#!/usr/bin/env bash
# Builds a single-file Flatpak from a Linux release binary.
#
#   packaging/flatpak/build.sh target/x86_64-unknown-linux-gnu/release/icedcal dist/installers
#
# Needs flatpak and flatpak-builder, and installs org.freedesktop.Platform and Sdk
# from Flathub if they are missing. ICEDCAL_FLATPAK_VERSION, when it looks like
# 1.2.3, goes into the AppStream release entry; otherwise the Cargo.toml version
# does. ICEDCAL_FLATPAK_OWNER (uid:gid) is given the bundle, for builds in a
# root container over a checkout.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
here="$root/packaging/flatpak"
binary=${1:?usage: build.sh BINARY OUT_DIR}
out_dir=${2:?usage: build.sh BINARY OUT_DIR}
runtime_version=26.08
app_id=io.github.iamwehi.IcedCal

for tool in flatpak flatpak-builder; do
    command -v "$tool" >/dev/null 2>&1 || { echo "$tool is required" >&2; exit 1; }
done
[ -f "$binary" ] || { echo "binary not found: $binary" >&2; exit 1; }
binary=$(realpath "$binary")
mkdir -p "$out_dir"
out_dir=$(realpath "$out_dir")

if [ -n "${ICEDCAL_FLATPAK_VERSION:-}" ] \
    && [[ $ICEDCAL_FLATPAK_VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.]+)?$ ]]; then
    version=$ICEDCAL_FLATPAK_VERSION
else
    version=$(awk '
        $0 == "[workspace.package]" { in_pkg = 1; next }
        in_pkg && /^version = / { gsub(/"/, "", $3); print $3; exit }
        in_pkg && /^\[/ { exit }
    ' "$root/Cargo.toml")
fi
[ -n "$version" ] || { echo "could not read the version from Cargo.toml" >&2; exit 1; }
release_date=$(git -c safe.directory="$root" -C "$root" log -1 --format=%cs 2>/dev/null || true)
if ! printf '%s' "$release_date" | grep -Eq '^[0-9]{4}-[0-9]{2}-[0-9]{2}$'; then
    release_date=$(date -u +%F)
fi

fp_user=()
if ! flatpak info "org.freedesktop.Platform//$runtime_version" >/dev/null 2>&1 \
    || ! flatpak info "org.freedesktop.Sdk//$runtime_version" >/dev/null 2>&1; then
    if [ "$(id -u)" -ne 0 ]; then
        fp_user=(--user)
    fi
    flatpak remote-add --if-not-exists "${fp_user[@]}" flathub \
        https://dl.flathub.org/repo/flathub.flatpakrepo
    flatpak install -y --noninteractive "${fp_user[@]}" flathub \
        "org.freedesktop.Platform//$runtime_version" \
        "org.freedesktop.Sdk//$runtime_version"
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cp "$binary" "$work/icedcal"
chmod 755 "$work/icedcal"
# The shared desktop entry, with the icon named after the app id as Flatpak wants.
sed "s/^Icon=.*/Icon=$app_id/" "$root/packaging/linux/icedcal.desktop" > "$work/$app_id.desktop"
sed "s/version=\"[^\"]*\" date=\"[^\"]*\"/version=\"$version\" date=\"$release_date\"/" \
    "$here/$app_id.metainfo.xml" > "$work/$app_id.metainfo.xml"
cp "$root/packaging/icons/icedcal.svg" "$work/icon.svg"
cp "$root/packaging/icons/256x256.png" "$work/icon-256.png"
cp "$here/$app_id.yml" "$work/"

cd "$work"
flatpak-builder \
    "${fp_user[@]}" \
    --disable-rofiles-fuse \
    --force-clean \
    --disable-updates \
    --default-branch=stable \
    --repo="$work/repo" \
    --state-dir="$work/state" \
    "$work/build" \
    "$work/$app_id.yml"

# Resolve the binary against the Platform users run. A too-new glibc symbol
# shows up as "version `GLIBC_x' not found".
ldd_out=$(flatpak run \
    --filesystem="$work/build/files:ro" \
    --command=ldd \
    "org.freedesktop.Platform//$runtime_version" \
    "$work/build/files/bin/icedcal" 2>&1)
printf '%s\n' "$ldd_out"
if printf '%s\n' "$ldd_out" | grep -q 'not found'; then
    echo "the binary is missing libraries inside the Flatpak runtime" >&2
    exit 1
fi

bundle=$out_dir/icedcal.flatpak
flatpak build-bundle \
    --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
    "$work/repo" \
    "$bundle" \
    "$app_id" \
    stable
chmod a+r "$bundle"
if [ -n "${ICEDCAL_FLATPAK_OWNER:-}" ]; then
    chown "$ICEDCAL_FLATPAK_OWNER" "$bundle"
fi
echo "wrote $bundle"
