import { expect, test } from "bun:test";
import { botCount } from "../../../web/src/lib/bots";
import { keys } from "../../../web/src/lib/i18n";
import { isMine, setMe } from "../../../web/src/lib/mine";

const chat = (sessionId: string, cwd: string, owner?: string) => ({ sessionId, cwd, owner, summary: "", lastModified: 1, origin: "human" as const });

test("Today counts a team's members, and never the folder of a person who signs in", () => {
  const list = [chat("1", "/t/siam"), chat("2", "/t/siam/.purrbot-users/mai", "mai"), chat("3", "/home/purr/shop")];
  expect(botCount(list, 5)).toBe(5);
  expect(botCount(list)).toBe(2);
});

test("another person's chat is not yours, your own signed in one is", () => {
  setMe(null);
  expect(isMine(chat("2", "/x", "mai"), new Set(["2"]))).toBe(false);
  expect(isMine(chat("1", "/x"), new Set())).toBe(true);
  setMe("mai");
  expect(isMine(chat("2", "/x", "mai"), new Set())).toBe(true);
  setMe(null);
});

test("Mac key signs become the keys of another computer", () => {
  expect(keys("⇧⌘O", true)).toBe("Ctrl+Shift+O");
  expect(keys("⌘J and sync talk to it", true)).toBe("Ctrl+J and sync talk to it");
  expect(keys("⌘K", false)).toBe("⌘K");
});
