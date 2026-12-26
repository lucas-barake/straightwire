#!/bin/bash
# Runs the real scripts against a copy of the system folders. The commands in
# stub/ replace everything that would build, need a password or stop audio.
cd "$(dirname "$0")" || exit 1
here=$PWD repo=$PWD/../..
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export PATH="$here/stub:/usr/bin:/bin:/usr/sbin:/sbin"
unset SUDO_ASKPASS CARGO_TARGET_DIR
label=dev.lucasbarake.straightwire
failed=0

fresh() {
    export ROOT=$(mktemp -d "$work/XXXXXX")
    export DEVICES=$'  AppleUSB:MOTU:M2\tM2\n* BuiltIn\tMac Mic\n  Straightwire_UID\tStraightwire\n'
    mkdir -p "$ROOT"/Library/{Audio/Plug-Ins/HAL,LaunchDaemons,Logs} "$ROOT/repo"
    cp -R "$repo/scripts" "$repo/bundle" "$ROOT/repo/"
    cd "$ROOT/repo" || exit 1
    echo 1 > VERSION
    sed -i '' -e "s#/Library/#$ROOT/Library/#g" -e "s#/usr/local/#$ROOT/usr/local/#g" scripts/{install,uninstall}.sh
}
install() { scripts/install.sh "$@" >"$ROOT/out" 2>&1; }
driver() { cat "$ROOT/Library/Audio/Plug-Ins/HAL/Straightwire.driver/Contents/MacOS/Straightwire"; }
argument() { plutil -extract "ProgramArguments.$1" raw "$ROOT/Library/LaunchDaemons/$label.plist"; }
root_calls() { cat "$ROOT/calls" 2>/dev/null | wc -l | tr -d ' '; }
expect() {
    if [[ "$2" == "$3" ]]; then echo "ok    $1"; else echo "FAIL  $1: got [$2], want [$3]"; failed=1; fi
}

fresh
install --follow AppleUSB:MOTU:M2 --default-input
expect "a first install" "$? $(driver) $(argument 3) $(argument 4)" "0 driver 1 AppleUSB:MOTU:M2 --default-input"
expect "the agent keeps up with the audio device on a busy Mac" "$(plutil -extract ProcessType raw "$ROOT/Library/LaunchDaemons/$label.plist")" "Interactive"
echo 2 > VERSION
install --follow AppleUSB:MOTU:M2
expect "an upgrade installs the new source" "$? $(driver)" "0 driver 2"
rm "$ROOT/calls"
CARGO_FAIL=1 install --follow AppleUSB:MOTU:M2
expect "a failed build changes nothing" "$(($? != 0)) $(root_calls)" "1 0"
scripts/uninstall.sh >/dev/null 2>&1
expect "uninstalling leaves no files" "$? $(find "$ROOT/Library" "$ROOT/usr" -type f)" "0 "

fresh
scripts/build.sh >/dev/null 2>&1
echo 2 > VERSION
CARGO_TARGET_DIR=$ROOT/shared scripts/build.sh >/dev/null 2>&1
expect "a shared target folder" "$? $(cat build/Straightwire.driver/Contents/MacOS/Straightwire)" "0 driver 2"

for uid in Straightwire_UID --default-input; do
    fresh
    install --follow "$uid"
    expect "--follow $uid is refused" "$(($? != 0)) $(root_calls)" "1 0"
done

fresh
install --follow "MOTU M2"
expect "a UID that is not connected gets a warning" "$? $(grep -c 'not connected' "$ROOT/out")" "0 1"

fresh
DEVICES=$'* AppleUSB:Acme:Q2U\tQ2U  Pro\n' install
expect "the default input, with spaces in its name" "$? $(argument 3)" "0 AppleUSB:Acme:Q2U"

fresh
(umask 077; install --follow BuiltIn)
expect "a strict umask leaves the driver readable" "$(cd "$ROOT" && stat -f %Lp Library/Audio/Plug-Ins/HAL/Straightwire.driver{,/Contents/MacOS/Straightwire} usr/local/bin | xargs)" "755 644 755"

exit $failed
