import { useCallback, useEffect, useState } from "react";

import { getLogTail, openFolder } from "@/shared/ipc/commands";
import type { IpcError } from "@/shared/ipc/dto";
import { Button } from "@/shared/ui/button";

type Props = {
  /** Changes whenever the runtime state changes; the tail is refreshed then. */
  revision: number;
};

/** Last lines of server output. Mounted only while its section is open, so nothing is read otherwise. */
export function LogPanel({ revision }: Props) {
  const [lines, setLines] = useState<string[] | null>(null);
  const [error, setError] = useState<IpcError | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [refreshToken, setRefreshToken] = useState(0);

  useEffect(() => {
    let active = true;
    void getLogTail().then((result) => {
      if (!active) return;
      if (result.ok) {
        setLines(result.value);
        setError(null);
      } else {
        setError(result.error);
      }
    });
    return () => {
      active = false;
    };
  }, [revision, refreshToken]);

  const refresh = useCallback(() => {
    setRefreshToken((token) => token + 1);
  }, []);

  const copy = useCallback(() => {
    if (lines === null) return;
    navigator.clipboard.writeText(lines.join("\n")).then(
      () => {
        setNotice("Журнал скопирован");
      },
      () => {
        setNotice("Не удалось скопировать журнал");
      },
    );
  }, [lines]);

  const openLogs = useCallback(() => {
    void openFolder("logs").then((result) => {
      setNotice(result.ok ? null : result.error.message);
    });
  }, []);

  return (
    <div className="grid gap-2">
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="outline" size="sm" onClick={refresh}>
          Обновить
        </Button>
        <Button variant="outline" size="sm" disabled={lines === null || lines.length === 0} onClick={copy}>
          Копировать
        </Button>
        <Button variant="outline" size="sm" onClick={openLogs}>
          Открыть папку журналов
        </Button>
        {notice && (
          <span role="status" className="text-caption text-muted-foreground">
            {notice}
          </span>
        )}
      </div>
      {error && <p className="text-caption text-destructive">{error.message}</p>}
      <pre
        aria-label="Журнал сервера"
        tabIndex={0}
        className="h-64 overflow-auto rounded-md border bg-muted/40 p-2 font-mono text-meta whitespace-pre-wrap break-all select-text"
      >
        {lines === null ? "Загрузка…" : lines.length > 0 ? lines.join("\n") : "Журнал пуст."}
      </pre>
    </div>
  );
}
