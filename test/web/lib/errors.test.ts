import { expect, test } from "bun:test";
import { said } from "../../../web/src/lib/errors";
import { translate } from "../../../web/src/lib/i18n";

// the page as a Thai reader has it
const th = (source: string, args?: Record<string, string | number>) => translate("th", source).replace(/@[A-Za-z_]\w*/g, (m) => String(args?.[m] ?? m));

test("an error of the server is said in Thai, the service's Chinese sentence is left out", () => {
  const got = said("Z.ai refused the key (401): check it, or make a new one at z.ai. It says: 令牌已过期或验证不正确", th);
  expect(got).toStartWith("Z.ai ไม่รับ key");
  expect(got).toContain("401");
  expect(got).not.toMatch(/[㐀-鿿]|It says|refused/);
});

test("an English sentence of the service stays, a mixed one loses only its Chinese part", () => {
  const limit = "The key has no quota left right now (429): try again later, or with a smaller model. It says: Usage limit reached. Your limit will reset at 01:00:00";
  expect(said(limit, th)).toContain("Your limit will reset at 01:00:00");
  expect(said(limit, th)).not.toStartWith("The key");
  expect(said("Z.ai did not take the request (400). It says: 参数错误。", th)).not.toMatch(/参数/);
});

test("the commands under a refused key stay as they are", () => {
  const got = said("Z.ai refused the key (401): check it, or make a new one at z.ai.\n\nTo mend it, put the Z.ai (GLM) key in its file, and the next message works:\n\n    (umask 077; cat > '/k')    # paste", th);
  expect(got).toContain("    (umask 077; cat > '/k')    # paste");
  expect(got).not.toContain("To mend it");
});

test("what the page does not know is shown as it came, and English stays English", () => {
  expect(said("something nobody wrote a line for", th)).toBe("something nobody wrote a line for");
  expect(said("already running")).toBe("already running");
  expect(said("could not answer: no such room", th)).not.toMatch(/could not|no such/);
});
