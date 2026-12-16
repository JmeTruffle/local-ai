import * as React from "react";
import { ChevronRight } from "lucide-react";
import { Collapsible as CollapsiblePrimitive } from "radix-ui";

import { cn } from "@/shared/lib/cn";

type Props = {
  title: string;
  /** Short note on the right of the header, e.g. "требует перезапуска". */
  hint?: string;
  defaultOpen?: boolean;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  children: React.ReactNode;
  className?: string;
};

/** A section that is closed by default; its content is not rendered while closed. */
function CollapsibleSection({
  title,
  hint,
  defaultOpen = false,
  open,
  onOpenChange,
  children,
  className,
}: Props) {
  return (
    <CollapsiblePrimitive.Root
      defaultOpen={defaultOpen}
      open={open}
      onOpenChange={onOpenChange}
      className={cn("rounded-lg border", className)}
    >
      <CollapsiblePrimitive.Trigger className="group flex h-10 w-full items-center gap-2 rounded-lg px-3 text-left font-semibold outline-none hover:bg-muted/50">
        <ChevronRight
          className="size-4 text-muted-foreground transition-transform duration-100 group-data-[state=open]:rotate-90"
          strokeWidth={1.75}
          aria-hidden
        />
        <span className="flex-1">{title}</span>
        {hint && <span className="text-meta font-normal text-muted-foreground">{hint}</span>}
      </CollapsiblePrimitive.Trigger>
      <CollapsiblePrimitive.Content className="border-t px-3 py-3">{children}</CollapsiblePrimitive.Content>
    </CollapsiblePrimitive.Root>
  );
}

export { CollapsibleSection };
