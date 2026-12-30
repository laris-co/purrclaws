#!/usr/bin/env python3
"""sign.py <App.app> <bundle id> <device udid>: sign a built app with a permit that is on this Mac already.

Xcode's automatic signing gives up in two cases that are fine here: a revoked certificate with the same name lies beside
the good one, or the account may not make a new permit now. So: take the provisioning profile that names this device and
fits the id (its own, else the team's wildcard), and a certificate that is in the profile and in this keychain.
Exit 3: no such pair here. Nothing is made, changed or revoked at Apple.
"""
import datetime, hashlib, pathlib, plistlib, re, shutil, subprocess, sys

app, bundle, udid = pathlib.Path(sys.argv[1]), sys.argv[2], sys.argv[3]
run = lambda *a: subprocess.run(a, capture_output=True, text=True)
# "(CSSMERR_TP_CERT_REVOKED)" stands behind the ones that Apple took back
mine = {m[1] for l in run("security", "find-identity", "-v", "-p", "codesigning").stdout.splitlines() if "CSSMERR" not in l and (m := re.search(r"\b([0-9A-F]{40})\b", l))}
home, fits = pathlib.Path.home() / "Library", []
for d in ("Developer/Xcode/UserData/Provisioning Profiles", "MobileDevice/Provisioning Profiles"):
    for f in (home / d).glob("*.mobileprovision"):
        try:
            p = plistlib.loads(subprocess.run(["security", "cms", "-D", "-i", f], capture_output=True).stdout)
        except Exception:
            continue
        team, _, name = p.get("Entitlements", {}).get("application-identifier", "").partition(".")
        certs = [c for x in p.get("DeveloperCertificates", []) if (c := hashlib.sha1(x).hexdigest().upper()) in mine]
        if name in (bundle, "*") and udid in p.get("ProvisionedDevices", []) and certs and p["ExpirationDate"] > datetime.datetime.now():
            fits.append((name == bundle, p["ExpirationDate"], f, team, certs[0], p["Entitlements"].get("get-task-allow", False)))
if not fits:
    sys.exit(3)
exact, until, profile, team, cert, debug = max(fits, key=lambda x: x[:2])
rights = app.parent / "purrclaws.entitlements"
rights.write_bytes(plistlib.dumps({
    "application-identifier": f"{team}.{bundle}", "com.apple.developer.team-identifier": team,
    "get-task-allow": debug, "keychain-access-groups": [f"{team}.{bundle}"],
}))
shutil.copyfile(profile, app / "embedded.mobileprovision")
parts = [*app.rglob("*.dylib"), *app.rglob("*.framework")]
for what, more in [(x, []) for x in parts] + [(app, ["--entitlements", rights])]:
    r = run("codesign", "--force", "--sign", cert, "--timestamp=none", *more, what)
    if r.returncode:
        sys.exit(f"codesign {what.name}: {r.stderr.strip()}\nIn ssh the keychain is closed: run this in a terminal of your own login.")
r = run("codesign", "--verify", "--deep", "--strict", app)
if r.returncode:
    sys.exit(r.stderr.strip())
print(f"signed with {'its own' if exact else 'the team’s wildcard'} permit, good until {until:%Y-%m-%d}")
