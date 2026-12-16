import { useState } from "react";

import type { IpcError } from "@/shared/ipc/dto";
import { Button } from "@/shared/ui/button";
import { Dialog, DialogClose, DialogContent, DialogFooter } from "@/shared/ui/dialog";

/** Deleting a chat is the only irreversible chat action: it is confirmed here. */
export function DeleteDialog({
  title,
  open,
  onOpenChange,
  onDelete,
}: {
  title: string;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onDelete: () => Promise<IpcError | null>;
}) {
  const [error, setError] = useState<IpcError | null>(null);
  const [pending, setPending] = useState(false);
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        setError(null);
        onOpenChange(next);
      }}
    >
      <DialogContent
        title="Удалить чат?"
        description={
          <>
            «{title}» и все его сообщения будут удалены без возможности восстановления. Удалённый текст может
            оставаться в свободных страницах файла базы данных, пока она не будет сжата.
          </>
        }
      >
        {error && <p className="text-caption text-destructive">{error.message}</p>}
        <DialogFooter>
          <DialogClose asChild>
            <Button variant="ghost">Отмена</Button>
          </DialogClose>
          <Button
            variant="destructive"
            disabled={pending}
            onClick={() => {
              setPending(true);
              void onDelete().then((failure) => {
                setPending(false);
                if (failure) setError(failure);
                else onOpenChange(false);
              });
            }}
          >
            Удалить
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

/** Links from replies leave the app only after the user sees the address. */
export function LinkDialog({
  url,
  onClose,
  onOpen,
}: {
  url: string | null;
  onClose: () => void;
  onOpen: (url: string) => void;
}) {
  return (
    <Dialog
      open={url !== null}
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <DialogContent
        title="Открыть ссылку в браузере?"
        description="Ссылку предложила модель. Проверьте адрес перед открытием."
      >
        <p className="font-mono text-meta break-all select-text">{url}</p>
        <DialogFooter>
          <DialogClose asChild>
            <Button variant="ghost">Отмена</Button>
          </DialogClose>
          <Button
            onClick={() => {
              if (url) onOpen(url);
              onClose();
            }}
          >
            Открыть
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

export function RenameDialog({
  title,
  open,
  onOpenChange,
  onRename,
}: {
  title: string;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onRename: (title: string) => Promise<IpcError | null>;
}) {
  const [value, setValue] = useState(title);
  const [error, setError] = useState<IpcError | null>(null);
  const valid = value.trim().length > 0 && value.trim().length <= 200;
  const save = () => {
    if (!valid) return;
    void onRename(value.trim()).then((failure) => {
      if (failure) setError(failure);
      else onOpenChange(false);
    });
  };
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        setValue(title);
        setError(null);
        onOpenChange(next);
      }}
    >
      <DialogContent title="Переименовать чат">
        <input
          aria-label="Название чата"
          autoFocus
          value={value}
          maxLength={200}
          onChange={(e) => {
            setValue(e.target.value);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") save();
          }}
          className="h-8 rounded-md border border-input bg-background px-2.5 outline-none focus-visible:outline-2"
        />
        {error && <p className="text-caption text-destructive">{error.message}</p>}
        <DialogFooter>
          <DialogClose asChild>
            <Button variant="ghost">Отмена</Button>
          </DialogClose>
          <Button disabled={!valid} onClick={save}>
            Сохранить
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
