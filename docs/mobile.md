# purrclaws on a phone and a tablet

Nat, 2026-12-07: "design our app in mobile … ipad mini, iphone duo, iphone and ipad pro … make server scan to pair".
Designed first in Paper (file "purrbot — Chat skin", page "m · Mobile — phone + tablet": M1 Today, M2 Chat,
M3 Live board sheet, T1 iPad mini split view, P1 Scan to pair), then built into the web app, so it works in Safari,
in the home-screen web app and in a native app (`apps/ios`, below) that has its own screens.

## Sizes

| width | layout | devices (checked in the iOS 27.2 simulator) |
|---|---|---|
| < 640 px | **phone**: one column, a floating tab bar (Today · Chats · Live · Tasks · More), the sidebar as a drawer behind More | iPhone 18 Pro, iPhone Duo (open, it reports a phone width) |
| 640–1023 px | **split view**: the sidebar stays beside the page | iPad mini (744 px) |
| ≥ 1024 px | desktop, unchanged | iPad Pro 13" |

`web/src/mobile/useSize.ts` holds the breakpoints; the old drawer breakpoint (767 px) moved to 639 px so an iPad mini
keeps its sidebar.

## Phone screens (`web/src/mobile/`)

- **Today** (`MobileToday.tsx`, the phone's home): "Right now": the sessions that ask you (amber, with Reply), how many
  are working, the tasks still open (`GET /api/tasks`, links to Tasks) and **Open live board**; then **Your bots** as a
  row of cats with a state dot.
- **Chats** (`MobileChats.tsx`, route `#/chats`, also on tablet and desktop): every session, the ones that ask you
  first, filtered by All / Needs you / Working.
- **Live board sheet** (`LiveSheet.tsx` on `Sheet.tsx`): what is live on this machine, without leaving Today; the full
  board stays on the Live tab. `#/?live=1` opens it from a link; moving to any other page (a row, a tab, Back) closes it,
  and Close drops `?live=1` so a reload does not open it again.
- Colours (`tone.ts`): amber = asks you, the look's accent = working, green = idle. Every other colour comes from
  the look's tokens, so all four looks and dark mode work.

Settings (Classic look) puts each label above its control when the card is narrower than 560 px (a container query),
which covers a phone and the iPad mini's split view.

A chat (`#/s/…`) keeps the whole screen: no tab bar, the composer at the bottom. Its header is cut down on a phone: a
back arrow to Chats, the title, the pin and the live badge; the session id and the ask / summon / peek commands stay on
wider screens, and the "is writing this session" pill scrolls sideways instead of running off the screen.

## Scan to pair

A phone reaches purrbot over the tailnet (`tailscale serve`, HTTPS) and must be paired once (`server/http/pair.ts`).

- On the computer: sidebar → the phone icon, or Settings → Phone → **Pair a phone** (`#/pair`). The page shows a QR
  code of the pairing link (`GET /api/pair`: link + SVG, made at run time; only this computer or a device already
  paired gets it). **New code** (unpairs every device) works only on the computer itself.
- On the phone: point the camera (or the purrclaws app's Pair a computer) at the code and tap the link.
  The page puts the QR code beside the steps only when its card is wide enough (a container query), so an iPad mini
  in portrait gets the code above the steps.
- In a terminal: `purrbot pair` prints the same link and QR code (`qrencode` if installed, otherwise `uqr`).
- `PURRBOT_PAIR_BASE=https://name:port` overrides the address when something else than `tailscale serve` is in front
  of purrbot (also used for test servers, so screenshots show no real address).

## The app for iPhone and iPad

`apps/ios` is all native (SwiftUI), made from OC Next's code: the team and every chat in a list, the chat beside it with its
Allow and Deny cards, tasks, groups, settings, in Thai and English. It is `co.laris.purrclaws` with `purrclaws://` links and
lies beside purrbot's app. It has no terminal, no Live board and no office: those are in the web page.

```
xcrun devicectl list devices                                                   # the id of your iPhone or iPad
apps/ios/install.sh <device-id> https://<machine>.<tailnet>.ts.net:<port>      # build, sign, install, open
VIA=you@other-mac apps/ios/install.sh <device-id> https://…                    # the device is paired with another Mac
```

With the address the first start opens your server, without a scan: over the tailnet it knows you by your login
(`PURRBOT_TAILNET_USERS`). Without one the app asks for the pairing code. The address stays in the app that you build; nothing
of it is in the repo. The device needs Developer Mode (Settings > Privacy & Security) and iOS or iPadOS 26.

`apps/ios/sign.py` signs with a permit that lies on the Mac already: the app's own, or the team's wildcard, and a certificate
that is in it and not revoked. Where there is none, Xcode makes one. A new build over the old one keeps the servers in it.

### Talking instead of typing

The wave beside the send button starts it: you talk, it goes out when you pause, the answer is read aloud, and it listens again. A
tap on the big button stops the reading, sends at once, or rests. The device's own recognizer makes the words, in the language of the
app; where it has no model for that language Apple's server does, and the bar says so. The server gets words, never sound. A card
that asks for permission is answered with a finger, never by voice. It ends when you open another chat or leave the app.

## Checking it

Simulators named `purrbot iPhone-18-Pro`, `purrbot iPhone-Duo`, `purrbot iPad-mini-A17-Pro`,
`purrbot iPad-Pro-13-inch-M5-12GB` (Safari on `http://127.0.0.1:5747`, the dev server). They are also reachable in a
browser through tapflow (`tapflow start`, dashboard on port 4000 of this computer).
