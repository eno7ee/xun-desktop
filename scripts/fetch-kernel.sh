#!/usr/bin/env sh
# Download the kernel release pinned by KERNEL_VERSION and install it as the
# client sidecar (DIR/bin/xun[.exe]).
#
# Usage: scripts/fetch-kernel.sh [--version VER] [--dest DIR] [--repo OWNER/REPO]
#
#   --version VER       kernel semver (default: KERNEL_VERSION at the repo root)
#   --dest DIR          install root; the binary lands in DIR/bin/ (default: repo root)
#   --repo OWNER/REPO   release host (default: eno7ee/xun)
#
# Auth: gh uses its saved login or GH_TOKEN / GITHUB_TOKEN. Contract (tag, asset naming, checksum): docs/release/kernel-releases.md
set -eu

die() {
  echo "error: $*" >&2
  exit 1
}

usage() {
  cat <<'EOF'
Usage: scripts/fetch-kernel.sh [--version VER] [--dest DIR] [--repo OWNER/REPO]

  --version VER       kernel semver (default: KERNEL_VERSION at the repo root)
  --dest DIR          install root; the binary lands in DIR/bin/ (default: repo root)
  --repo OWNER/REPO   release host (default: eno7ee/xun)

The release tag is v{VER} and the asset is xun-{VER}-{os}-{arch}[.exe]
plus the same name with .sha256. Use gh auth login or provide GH_TOKEN.
EOF
}

repo_dir=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd -P)
version=""
dest="$repo_dir"
repo="eno7ee/xun"

while [ $# -gt 0 ]; do
  case "$1" in
    --version)
      [ $# -ge 2 ] || die "--version needs a value"
      version=$2
      shift 2
      ;;
    --dest)
      [ $# -ge 2 ] || die "--dest needs a value"
      dest=$2
      shift 2
      ;;
    --repo)
      [ $# -ge 2 ] || die "--repo needs a value"
      repo=$2
      shift 2
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      die "unknown option '$1' (see --help)"
      ;;
  esac
done

if [ -z "$version" ]; then
  pinned="$repo_dir/KERNEL_VERSION"
  [ -f "$pinned" ] || die "no --version and $pinned is missing"
  version=$(tr -d '[:space:]' <"$pinned")
fi
version=${version#v}
[ -n "$version" ] || die "empty kernel version"

# The release contract names assets by the OS/arch the kernel was built for.
case "$(uname -s)" in
  Linux) os=linux ;;
  Darwin) os=macos ;;
  MINGW* | MSYS* | CYGWIN*) os=windows ;;
  *) die "unsupported OS: $(uname -s) (assets exist for linux / macos / windows)" ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch=x86_64 ;;
  aarch64 | arm64) arch=aarch64 ;;
  *) die "unsupported arch: $(uname -m)" ;;
esac

asset="xun-$version-$os-$arch"
binary="xun"
if [ "$os" = windows ]; then
  asset="$asset.exe"
  binary="xun.exe"
fi

command -v gh >/dev/null 2>&1 ||
  die "gh CLI not found (install GitHub CLI, or build from source with scripts/build-kernel.sh)"

tag="v$version"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT HUP INT TERM

echo "==> downloading $asset from $repo ($tag)"
gh release download "$tag" --repo "$repo" \
  --pattern "$asset" --pattern "$asset.sha256" --dir "$tmp" ||
  die "download failed: check tag $tag, the asset name, and gh auth for $repo"
[ -f "$tmp/$asset" ] || die "release $tag has no asset $asset"
[ -f "$tmp/$asset.sha256" ] || die "release $tag has no asset $asset.sha256"

if command -v sha256sum >/dev/null 2>&1; then
  (cd "$tmp" && sha256sum -c "$asset.sha256" >/dev/null) || die "sha256 mismatch for $asset"
elif command -v shasum >/dev/null 2>&1; then
  (cd "$tmp" && shasum -a 256 -c "$asset.sha256" >/dev/null) || die "sha256 mismatch for $asset"
else
  die "no sha256sum or shasum available to verify $asset"
fi

chmod +x -- "$tmp/$asset"
reported=$("$tmp/$asset" --version) || die "could not run $asset --version"
reported=$(printf '%s' "$reported" | tr -d '\r')
[ "$reported" = "xun $version" ] || die "$asset reports $reported, expected xun $version"

install_dir="$dest/bin"
mkdir -p -- "$install_dir"
cp -- "$tmp/$asset" "$install_dir/$binary"
chmod +x -- "$install_dir/$binary"
echo "==> installed $install_dir/$binary ($reported)"
