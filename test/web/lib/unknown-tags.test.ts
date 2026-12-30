import { expect, test } from "bun:test";
import { Marked } from "marked";
import { unknownTagsAsText } from "../../../web/src/lib/unknownTags";

const md = new Marked({ gfm: true, breaks: true, renderer: { html: ({ text }) => unknownTagsAsText(text) } });
const html = (text: string) => (md.parse(text, { async: false }) as string).trim();

test("words in angle brackets stay words", () => {
  expect(html('purrbot send shop "<step>" --to <session id> --ws demo')).toBe(
    "<p>purrbot send shop &quot;&lt;step&gt;&quot; --to &lt;session id&gt; --ws demo</p>",
  );
  // alone on its line it is a block of HTML to Markdown
  expect(html("<your-3-lines>\nand more")).toContain("&lt;your-3-lines&gt;\nand more");
  expect(html("`<step>`")).toBe("<p><code>&lt;step&gt;</code></p>");
});

test("a tag of a page is left to the sanitizer", () => {
  expect(html("a<br>b <kbd>Esc</kbd>")).toBe("<p>a<br>b <kbd>Esc</kbd></p>");
  expect(html("<script>alert(1)</script>")).toBe("<script>alert(1)</script>");
  // nothing inside an unknown tag becomes a tag of its own
  expect(html('<step title="<img src=x onerror=alert(1)>">')).not.toMatch(/<step/);
});
