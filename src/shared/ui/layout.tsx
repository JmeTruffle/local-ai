import type { ReactNode } from "react";

import { cn } from "@/shared/lib/cn";

/** Page title (20/600), one optional line of explanation, actions on the right. */
export function PageHeader({
  title,
  description,
  actions,
}: {
  title: string;
  description?: string;
  actions?: ReactNode;
}) {
  return (
    <header className="flex flex-wrap items-start justify-between gap-x-4 gap-y-2">
      <div className="min-w-0">
        <h1 className="text-title font-semibold">{title}</h1>
        {description && <p className="mt-1 text-caption text-muted-foreground">{description}</p>}
      </div>
      {actions && <div className="flex shrink-0 items-center gap-2">{actions}</div>}
    </header>
  );
}

/** A group with a 13/600 muted heading; no card around it. */
export function Section({
  title,
  children,
  className,
}: {
  title: string;
  children: ReactNode;
  className?: string;
}) {
  return (
    <section className={cn("grid gap-2", className)} aria-label={title}>
      <h2 className="text-caption font-semibold text-muted-foreground">{title}</h2>
      {children}
    </section>
  );
}

/** Settings row: name and explanation on the left, control on the right, hairline between rows. */
export function SettingRow({
  label,
  description,
  htmlFor,
  children,
}: {
  label: string;
  description?: ReactNode;
  htmlFor?: string;
  children?: ReactNode;
}) {
  const name = htmlFor ? (
    <label htmlFor={htmlFor} className="font-medium">
      {label}
    </label>
  ) : (
    <span className="font-medium">{label}</span>
  );
  return (
    <div className="@container border-b py-3 last:border-b-0">
      <div className="flex flex-col gap-2 @md:flex-row @md:items-center @md:justify-between @md:gap-6">
        <div className="grid min-w-0 gap-0.5">
          {name}
          {description && <div className="text-caption text-muted-foreground">{description}</div>}
        </div>
        {children && <div className="flex shrink-0 flex-wrap items-center gap-2">{children}</div>}
      </div>
    </div>
  );
}

/** Path, version or flag: 12px monospace, selectable, wraps anywhere. */
export function Mono({ children, className }: { children: ReactNode; className?: string }) {
  return <span className={cn("font-mono text-meta break-all select-text", className)}>{children}</span>;
}

/** Label/value pairs in a compact two-column grid that becomes one column when narrow. */
export function Facts({ items }: { items: readonly (readonly [string, ReactNode])[] }) {
  return (
    <dl className="@container">
      <div className="grid grid-cols-1 gap-x-6 gap-y-1.5 @sm:grid-cols-[11rem_1fr]">
        {items.map(([label, value]) => (
          <div key={label} className="contents">
            <dt className="text-caption text-muted-foreground">{label}</dt>
            <dd className="min-w-0 tabular-nums">{value}</dd>
          </div>
        ))}
      </div>
    </dl>
  );
}
