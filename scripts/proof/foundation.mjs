// The web page on the Rust server: settings are read and saved through it.
export default async ({ page, open, shot, api }) => {
  await open("/settings", 1500);
  await shot("settings-on-rust");
  const info = await api("/api/info");
  console.log("server:", info.version, info.machine);
};
