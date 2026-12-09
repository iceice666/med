#!/bin/sh
# Print the Homebrew cask for med's GitHub release <tag>, for a tap
# (written for Homebrew 7, which runs install steps in a sandbox): it
# installs med.app, puts `med` on PATH and its shell completions where
# Homebrew keeps them. The checksum is the one GitHub keeps for the
# zipped app, so nothing is downloaded unless GitHub has none. The
# completions are in the app from the release after v0.2.9 on.
# Usage: scripts/homebrew-cask.sh <tag> > Casks/med.rb   (needs gh)
set -eu
tag="$1"
version="${tag#v}"
zip="med_${version}_aarch64.app.zip"
digest="$(gh release view "$tag" --repo iceice666/med --json assets \
  --jq ".assets[] | select(.name == \"$zip\") | .digest")"
case "$digest" in
  sha256:*) sha256="${digest#sha256:}" ;;
  # No checksum kept for it: worked out from the zip itself.
  *)
    sum="$(command -v sha256sum || echo "shasum -a 256")"
    sha256="$(gh release download "$tag" --repo iceice666/med --pattern "$zip" --output - | $sum | cut -d' ' -f1)"
    [ "${#sha256}" = 64 ] || { echo "$tag has no $zip" >&2; exit 1; }
    ;;
esac
cat <<EOF
cask "med" do
  version "$version"
  sha256 "$sha256"

  url "https://github.com/iceice666/med/releases/download/v#{version}/med_#{version}_aarch64.app.zip"
  name "med"
  desc "Modal (vim-style) code editor"
  homepage "https://github.com/iceice666/med"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on arch: :arm64
  depends_on macos: :ventura

  app "med.app"
  binary "#{appdir}/med.app/Contents/MacOS/med"
  bash_completion "#{appdir}/med.app/Contents/Resources/completions/med.bash"
  zsh_completion "#{appdir}/med.app/Contents/Resources/completions/_med"
  fish_completion "#{appdir}/med.app/Contents/Resources/completions/med.fish"

  # Signed by no Apple developer: without this, macOS calls it damaged.
  postflight_steps do
    run "/usr/bin/xattr", args: ["-dr", "com.apple.quarantine", "{{appdir}}/med.app"]
  end

  zap trash: [
    "~/.config/med",
    "~/.local/state/med",
  ]
end
EOF
