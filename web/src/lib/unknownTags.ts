// `purrbot send shop "<step>" --to <session id>`: an agent writes words in angle brackets for "put yours here", and Markdown
// takes them for tags of a page, which show nothing. A tag no page has stays the text it is.
const TAGS = new Set(
  (
    "a abbr acronym address area article aside audio b base bdi bdo big blink blockquote body br button canvas caption center cite code col " +
    "colgroup content data datalist dd decorator del details dfn dialog dir div dl dt element em embed fieldset figcaption figure " +
    "font footer form frame frameset h1 h2 h3 h4 h5 h6 head header hgroup hr html i iframe image img input ins kbd label legend li " +
    "link main map mark marquee math menu menuitem meta meter nav nobr noembed noframes noscript object ol optgroup option output p " +
    "param picture plaintext pre progress q rp rt ruby s samp script search section select shadow slot small source spacer span " +
    "strike strong style sub summary sup svg table tbody td template textarea tfoot th thead time title tr track tt u ul var video " +
    "wbr xmp"
  ).split(" "),
);
const escape = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

// what Markdown handed over as HTML, with the tags nobody knows as text; the rest is DOMPurify's to judge, as before
export const unknownTagsAsText = (html: string) =>
  html.replace(/<\/?([a-zA-Z][^\s/>]*)[^>]*>/g, (tag, name: string) => (TAGS.has(name.toLowerCase()) ? tag : escape(tag)));
