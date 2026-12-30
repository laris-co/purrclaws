// The environment picker of the composer: the server's own, or the folder's .envrc (direnv). The model key is the
// server's (Settings > Engines) unless the folder brings one. There is a choice only in a folder with an .envrc, so
// anywhere else the picker is not there. Values never reach the browser.
import { KeyRound } from "lucide-react";
import { type AuthOptions } from "../lib/api";
import { t } from "../lib/i18n";
import { Picker } from "../components/ui";

export function EnvPicker({ value, options, onChange, labelClass }: { value: string; options: AuthOptions; onChange: (a: string) => void; labelClass?: string }) {
  const f = options.folder;
  if (f.status === "none") return null;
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
      label={value === "folder" ? t("Folder .envrc") : t("Server env")}
      labelClass={labelClass}
      options={[
        { value: "server", label: t("Server env"), note: t("What purrclaws itself started with, and its GLM key") },
        {
          value: "folder",
          label: blocked ? t("Folder .envrc (blocked)") : t("Folder .envrc"),
          disabled: blocked,
          note: blocked ? t("Run direnv allow in the folder first") : f.hasClaudeAuth ? t("This folder's variables, and its own model key") : t("This folder's variables, through direnv; the GLM key stays the server's"),
        },
      ]}
    />
  );
}
