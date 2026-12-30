// The environment picker of the composer: the server's own, the folder's .envrc (direnv), or another GLM key from
// Settings > Engines. The key is the server's unless the folder or the choice brings one. There is a choice only in a folder
// with an .envrc or when Settings has more keys, so anywhere else the picker is not there. Values never reach the browser.
import { KeyRound } from "lucide-react";
import { type AuthOptions } from "../lib/api";
import { t } from "../lib/i18n";
import { isGlmHost } from "../lib/engines";
import { Picker } from "../components/ui";

export function EnvPicker({ value, options, onChange, labelClass }: { value: string; options: AuthOptions; onChange: (a: string) => void; labelClass?: string }) {
  const f = options.folder;
  const keys = (options.providers ?? []).filter((p) => isGlmHost(p.host));
  const chosen = value.startsWith("provider:") ? value.slice(9) : null;
  if (f.status === "none" && !keys.length && !chosen) return null;
  const blocked = f.status === "blocked";
  return (
    <Picker
      className="shrink"
      ariaLabel={t("Environment")}
      title={f.message ?? t("Which variables and which model key a turn in this folder gets")}
      icon={<KeyRound size={13} strokeWidth={2} />}
      width={330}
      value={value}
      onChange={onChange}
      chevron={12}
      label={chosen ? (keys.find((k) => k.id === chosen)?.name ?? chosen) : value === "folder" ? t("Folder .envrc") : t("Server env")}
      labelClass={labelClass}
      options={[
        { value: "server", label: t("Server env"), note: t("What purrclaws itself started with, and its GLM key") },
        ...(f.status === "none" ? [] : [{
          value: "folder",
          label: blocked ? t("Folder .envrc (blocked)") : t("Folder .envrc"),
          disabled: blocked,
          note: blocked ? t("Run direnv allow in the folder first") : f.hasClaudeAuth ? t("This folder's variables, and its own model key") : t("This folder's variables, through direnv; the GLM key stays the server's"),
        }]),
        ...keys.map((k) => ({ value: `provider:${k.id}`, label: k.name, group: t("More GLM keys"), note: t("This key instead of the server's, with the folder's variables") })),
        ...(chosen && !keys.some((k) => k.id === chosen) ? [{ value, label: chosen, group: t("More GLM keys"), note: t("Not in Settings → Engines any more") }] : []),
      ]}
    />
  );
}
