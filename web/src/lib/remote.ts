// Kept apart from util.ts (which loads DOMPurify and marked for the browser) so tests can load it.
// An image in an answer loads only from this server, data: or blob: (review 4 #3); anything else is remote.
export function remoteSrc(src: string): boolean {
  // as a browser reads an address: tabs and line breaks are not there, and a backslash is a slash
  const v = src.replace(/[\t\n\r]/g, "").trim();
  if (/^(data:image\/|blob:)/i.test(v)) return false;
  return /^[\\/]{2}/.test(v) || /^[a-z][a-z0-9+.-]*:/i.test(v) || /^\\/.test(v);
}
