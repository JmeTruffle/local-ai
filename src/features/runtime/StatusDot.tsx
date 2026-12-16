import { Loader2 } from "lucide-react";

import { cn } from "@/shared/lib/cn";

import type { Tone } from "./format";

const DOT: Record<Exclude<Tone, "busy">, string> = {
  neutral: "bg-muted-foreground/60",
  success: "bg-success",
  destructive: "bg-destructive",
  info: "bg-info",
};

/** State marker; the state is always also given as text next to it. */
export function StatusDot({ tone, className }: { tone: Tone; className?: string }) {
  if (tone === "busy") {
    return (
      <Loader2
        className={cn("size-3.5 shrink-0 animate-spin text-muted-foreground", className)}
        strokeWidth={1.75}
        aria-hidden
      />
    );
  }
  return <span className={cn("size-2 shrink-0 rounded-full", DOT[tone], className)} aria-hidden />;
}
