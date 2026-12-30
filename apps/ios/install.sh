#!/bin/zsh
# Build purrclaws for iPhone / iPad and install it on a device over Wi-Fi.
#   ./install.sh <device-id> [https address of your server]     # ids: xcrun devicectl list devices
# With an address the app opens that server at its first start: no scan. It stays in the app you built, not in the repo.
#   VIA=you@other-mac ./install.sh <device-id> [address]        # the device is paired with another Mac: build here, install there
#   QUIET=1 ./install.sh …                                      # do not open it: somebody is using the device
set -o pipefail
cd "${0:A:h}"
DEV=${1:?usage: install.sh <device-id> [https address of your server]}
SERVER=${2:-}
BID=co.laris.purrclaws
case $SERVER in ""|https://*) ;; *) print -u2 "the address starts with https:// (tailscale serve gives one)"; exit 64 ;; esac
on() { if [ -n "$VIA" ]; then ssh "$VIA" "$@"; else eval "$@"; fi }
UDID=$(on "xcrun devicectl device info details --device $DEV 2>/dev/null" | awk 'tolower($0) ~ /[• ]udid:/ {print $NF; exit}')
[ -n "$UDID" ] || { print -u2 "no answer from $DEV: is it on, unlocked and in the same Wi-Fi? xcrun devicectl list devices"; exit 65; }
echo "== xcodegen"; xcodegen generate -q || exit 10
BUILD=(xcodebuild -project Purrclaws.xcodeproj -scheme Purrclaws -configuration Release -destination 'generic/platform=iOS'
  -derivedDataPath build/dd "PURRCLAWS_SERVER=$SERVER" "CURRENT_PROJECT_VERSION=$(TZ=Asia/Bangkok date +%y%j%H%M)")
say() { grep -E '(error:|\*\* BUILD|Signing Identity|Provisioning Profile)' | sort -u | tail -20 }
APP=build/dd/Build/Products/Release-iphoneos/Purrclaws.app
echo "== build"; $BUILD CODE_SIGNING_ALLOWED=NO build 2>&1 | say; [ ${pipestatus[1]} -eq 0 ] || exit 20
echo "== sign"; python3 sign.py $APP $BID $UDID
case $? in
  0) ;;
  3) echo "no permit on this Mac names this device: Xcode makes one"; $BUILD -allowProvisioningUpdates build 2>&1 | say; [ ${pipestatus[1]} -eq 0 ] || exit 21 ;;
  *) exit 22 ;;
esac
if [ -n "$VIA" ]; then
  echo "== copy to the Mac that knows the device"
  T=$(ssh "$VIA" 'mktemp -d') && tar -C "${APP:h}" -cf - "${APP:t}" | ssh "$VIA" "tar -C $T -xf -" || exit 25
  APP=$T/${APP:t}
fi
echo "== install"; on "xcrun devicectl device install app --device $DEV '$APP'" 2>&1 | grep -E 'App installed|bundleID|ERROR|error' ; [ ${pipestatus[1]} -eq 0 ] || exit 30
if [ -z "$QUIET" ]; then echo "== launch"; on "xcrun devicectl device process launch --terminate-existing --device $DEV $BID" 2>&1 | tail -1; fi
echo "== done"
