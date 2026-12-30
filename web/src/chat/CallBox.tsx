// What a permission card is about, whole: the call itself, what hides in it, and what it does not say (a link that leads to
// another file, a file that makes programs run later). Every place with an Allow button shows this.
import { TriangleAlert } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { type Hints, callText } from "../lib/call";
import { t } from "../lib/i18n";

function Warn({ children }: { children: React.ReactNode }) {
  return (
    <p className="mt-2 flex items-start gap-1.5 text-[12.5px] leading-[18px] text-danger">
      <TriangleAlert size={14} className="mt-0.5 shrink-0" />
      <span className="min-w-0 break-words">{children}</span>
    </p>
  );
}

export function CallBox({ input, hints }: { input: unknown; hints: Hints }) {
  const { text, hidden, gaps } = callText(input);
  const box = useRef<HTMLPreElement>(null);
  const [more, setMore] = useState(false);
  useLayoutEffect(() => {
    const el = box.current;
    if (el) setMore(el.scrollHeight > el.clientHeight + 4);
  }, [text]);
  return (
    <>
      {hints.leadsTo?.map((l) => (
        <Warn key={l.path}>
          {l.to
            ? t("@path is a link. The file it means is @to", { "@path": l.path, "@to": l.to })
            : t("@path is a link that leads to nothing yet", { "@path": l.path })}
        </Warn>
      ))}
      {hints.startsPrograms?.map((p) => <Warn key={p}>{t("@path makes programs run later, without a question", { "@path": p })}</Warn>)}
      {hidden > 0 && <Warn>{t("There are characters in here that cannot be seen or that turn the text round. They are written out as \\u{…}")}</Warn>}
      {gaps > 0 && <Warn>{t("There are long gaps in here. They are counted, so look at what stands behind them")}</Warn>}
      <pre ref={box} dir="ltr" className="mt-2 max-h-56 overflow-auto rounded-lg bg-code p-2.5 font-mono text-[12px] break-words whitespace-pre-wrap [unicode-bidi:plaintext]">
        {text}
      </pre>
      {more && <p className="mt-1.5 text-[12.5px] leading-[18px] text-soft">{t("This is longer than the box: scroll to see all @n characters.", { "@n": text.length.toLocaleString() })}</p>}
    </>
  );
}
