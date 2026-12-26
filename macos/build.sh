#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
if [[ "$(uname -s)" != Darwin ]]; then
    echo "Arco Mac must be built on macOS with Xcode." >&2
    exit 1
fi
xcodebuild -version
xcodebuild -project ArcoMac.xcodeproj -scheme ArcoMac -configuration Release \
    -destination 'platform=macOS' -derivedDataPath .build \
    CODE_SIGN_IDENTITY=- CODE_SIGNING_REQUIRED=NO build
app="$PWD/.build/Build/Products/Release/Arco.app"
test -x "$app/Contents/MacOS/Arco"
codesign --verify "$app"
"$app/Contents/MacOS/Arco" --self-test
printf '\nBuilt and tested: %s\n' "$app"
if [[ "${1:-}" == "--run" ]]; then
    open "$app"
fi
