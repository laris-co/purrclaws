# purrclaws for iPhone and iPad

All native (SwiftUI): the list, the chat with its Allow and Deny cards, tasks, groups, settings. There is no web page in it.

```
xcrun devicectl list devices                                         # the id of your device
./install.sh <device-id> https://<machine>.<tailnet>.ts.net:<port>   # build, sign, install, open (docs/mobile.md)
```

Needs Xcode 27, xcodegen, and iOS or iPadOS 26.

## Where it comes from

The code is from [OC Next](https://github.com/nat-build-with-oracle/oc-next) at `b6d79e7` (MIT, see LICENSE; its own thanks are in
THIRD-PARTY-NOTICES.txt): `Sources/OracleCore` (the client, sessions, the queue), `Sources/OracleKit` (parts without a look) and
`App` (the look "Maus"). OC Next is a client of purrbot, and this server answers the same routes.

Changed here: the name, icon and words; the first start opens the server that install.sh was given; the team stands first in
the list; GLM's names. Parts of OracleCore that serve OC Next's other apps came along and are not used.
