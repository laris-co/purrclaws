// Where the server runs, asked once at the start (/api/info, main.tsx). In a container there is no desktop: no WezTerm,
// no window to open, so the page must not promise one.
export const place = { container: false };
