import { AlertCircle } from "lucide-react";

import { Alert, AlertDescription, AlertTitle } from "@/shared/ui/alert";
import { Facts, Mono } from "@/shared/ui/layout";

import type { AppInfoState } from "./useAppInfo";

export function AboutSection({ state }: { state: AppInfoState }) {
  if (state.status === "loading") return <p className="text-caption text-muted-foreground">Загрузка…</p>;
  if (state.status === "error") {
    return (
      <Alert variant="destructive">
        <AlertCircle aria-hidden />
        <AlertTitle>Не удалось получить сведения</AlertTitle>
        <AlertDescription>{state.error.message}</AlertDescription>
      </Alert>
    );
  }
  const { info } = state;
  const storage = info.storage;
  return (
    <Facts
      items={[
        ["Версия", <Mono key="v">{info.appVersion}</Mono>],
        [
          "Платформа",
          <Mono key="p">
            {info.os} / {info.arch}
          </Mono>,
        ],
        ["Папка данных", <Mono key="d">{info.dataDir ?? "не определена"}</Mono>],
        ["SQLite", <Mono key="s">{info.sqliteVersion}</Mono>],
        ...(storage.state === "ready"
          ? ([
              ["База данных", <Mono key="db">{storage.databasePath}</Mono>],
              ["Версия схемы", <Mono key="schema">{storage.schemaVersion}</Mono>],
            ] as const)
          : ([
              [
                "База данных",
                <Mono key="db" className="text-destructive">
                  недоступна: {storage.reason}
                  {storage.databasePath && ` (${storage.databasePath})`}
                </Mono>,
              ],
            ] as const)),
      ]}
    />
  );
}
