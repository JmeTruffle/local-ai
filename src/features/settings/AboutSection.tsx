import { AlertCircle } from "lucide-react";
import type { ReactNode } from "react";

import { Alert, AlertDescription, AlertTitle } from "@/shared/ui/alert";
import { Card, CardContent, CardHeader, CardTitle } from "@/shared/ui/card";

import type { AppInfoState } from "./useAppInfo";

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="grid grid-cols-[10rem_1fr] gap-3 py-1.5">
      <dt className="text-muted-foreground">{label}</dt>
      <dd className="min-w-0 font-mono text-xs leading-5 break-all select-text">{children}</dd>
    </div>
  );
}

export function AboutSection({ state }: { state: AppInfoState }) {
  return (
    <Card>
      <CardHeader>
        <CardTitle>О приложении</CardTitle>
      </CardHeader>
      <CardContent className="text-sm">
        {state.status === "loading" && <p className="text-muted-foreground">Загрузка…</p>}
        {state.status === "error" && (
          <Alert variant="destructive">
            <AlertCircle aria-hidden />
            <AlertTitle>Не удалось получить сведения</AlertTitle>
            <AlertDescription>{state.error.message}</AlertDescription>
          </Alert>
        )}
        {state.status === "ready" && (
          <dl>
            <Row label="Версия">{state.info.appVersion}</Row>
            <Row label="Платформа">
              {state.info.os} / {state.info.arch}
            </Row>
            <Row label="Папка данных">{state.info.dataDir ?? "не определена"}</Row>
            <Row label="SQLite">{state.info.sqliteVersion}</Row>
            {state.info.storage.state === "ready" ? (
              <>
                <Row label="База данных">{state.info.storage.databasePath}</Row>
                <Row label="Версия схемы">{state.info.storage.schemaVersion}</Row>
              </>
            ) : (
              <Row label="База данных">
                <span className="text-destructive">
                  недоступна: {state.info.storage.reason}
                  {state.info.storage.databasePath && ` (${state.info.storage.databasePath})`}
                </span>
              </Row>
            )}
          </dl>
        )}
      </CardContent>
    </Card>
  );
}
