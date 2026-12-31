# purrclaws for iPhone and iPad

All native (SwiftUI): who is in each team and what they do, every chat, what there is to do, and a cat open beside it, to talk to by
typing or by voice. There is no web page in it.

![A cat asks before it runs a command; every chat by the clock](../../docs/proof/desk-app/1-ask-and-chats.png)

```
xcrun devicectl list devices                                         # the id of your device
./install.sh <device-id> https://<machine>.<tailnet>.ts.net:<port>   # build, sign, install, open (docs/mobile.md)
```

Needs Xcode 27, xcodegen, and iOS or iPadOS 26.

## What is where

| | |
|---|---|
| `App/` | the app itself, its settings, and talking instead of typing (`VoiceTalk.swift`) |
| `Desk/` | the pages: teams, chats, tasks, the card of a cat, its menu, the finder, two cats side by side |
| `Sources/OracleCore` | asks the server and keeps what it said. `Reach/CatHouse.swift` makes of it what the pages show, `Reach/PurrReach.swift` does the asking, `ServerLine.swift` holds the line |
| `Sources/OracleKit` | parts that have behaviour but no look: Markdown, the text field, the scroll of a chat, words and times |
| `Tests/` | what the pages make of the server's answers |

Where the pages say oracle, computer and session, there is a cat, a workspace and a chat here: the head of `CatHouse.swift` says what
stands where.

## Checking it

```
xcodegen
xcodebuild -project Purrclaws.xcodeproj -scheme Checks -destination 'platform=iOS Simulator,name=iPad Pro 13-inch (M5)' test
```

The app itself can be driven from the command line, and says what it did (`Desk/Steps.swift` has the steps, also for a file, the megaphone and a group):

```
xcrun simctl launch --console booted co.laris.purrclaws --server http://127.0.0.1:4747 --look dark --lang th \
  --do "settled;fresh=Siam;reply=Run date with Bash;asks;answer=1;still;tell"
```

A simulator has no microphone, and often no speech recognizer: `SIMCTL_CHILD_PURRCLAWS_VOICE="say:hello"` before it gives the step
`talk` its words, or a path there a sound file.

## Where it comes from

`Desk/` and `Sources/` are from [OC Next](https://github.com/nat-build-with-oracle/oc-next) at `e70512a` (MIT, see LICENSE): the pages are
its Oracle Desk, which shows oracles on many computers and asks a Mac about them. Here they ask a purrclaws server. What that server has
no use for is gone (computers and ssh, sleep, tokens, canvases, plugins, notes); new are the chats and the tasks as pages, the card that
asks for permission, and the voice.
