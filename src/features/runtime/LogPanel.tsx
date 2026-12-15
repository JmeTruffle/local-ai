import { useCallback, useEffect, useState } from "react";

import { getLogTail } from "@/shared/ipc/commands";
import type { IpcError } from "@/shared/ipc/dto";
import { Button } from "@/shared/ui/button";

type Props = {
  /** Changes whenever the runtime state changes; the tail is refreshed then. */
  revision: number;
  logsDir: string | null;
};

/** Last lines of server output, loaded only while the panel is open. */
export function LogPanel({ revision, logsDir }: Props) {
  const [open, setOpen] = useState(false);
  const [lines, setLines] = useState<string[]>([]);
  const [error, setError] = useState<IpcError | null>(null);
  const [refreshToken, setRefreshToken] = useState(0);

  useEffect(() => {
    if (!open) return;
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
  }, [open, revision, refreshToken]);

  const refresh = useCallback(() => {
    setRefreshToken((token) => token + 1);
  }, []);

  return (
    <div className="grid gap-2">
      <div className="flex flex-wrap items-center gap-2">
        <Button
          variant="outline"
          size="sm"
          aria-expanded={open}
          onClick={() => {
            setOpen((value) => !value);
          }}
        >
          {open ? "Скрыть журнал сервера" : "Показать журнал сервера"}
        </Button>
        {open && (
          <Button variant="ghost" size="sm" onClick={refresh}>
            Обновить
          </Button>
        )}
      </div>
      {open && (
        <div className="grid gap-1">
          {logsDir && <p className="text-xs text-muted-foreground">Файлы журнала: {logsDir}</p>}
          {error && <p className="text-sm text-destructive">{error.message}</p>}
          <pre
            aria-label="Журнал сервера"
            className="max-h-72 overflow-auto rounded-md border bg-muted/40 p-2 font-mono text-xs leading-5 whitespace-pre-wrap break-all select-text"
          >
            {lines.length > 0 ? lines.join("\n") : "Журнал пуст."}
          </pre>
        </div>
      )}
    </div>
  );
}
