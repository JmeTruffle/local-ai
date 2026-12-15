import { Component, type ErrorInfo, type ReactNode } from "react";

import { Button } from "@/shared/ui/button";

type Props = { children: ReactNode };
type State = { error: Error | null };

/** Last-resort boundary: shows the failure instead of a blank window. */
export class ErrorBoundary extends Component<Props, State> {
  override state: State = { error: null };

  static getDerivedStateFromError(error: Error): State {
    return { error };
  }

  override componentDidCatch(error: Error, info: ErrorInfo): void {
    console.error("Unhandled UI error", error, info.componentStack);
  }

  override render(): ReactNode {
    if (this.state.error === null) return this.props.children;
    return (
      <div role="alert" className="mx-auto grid max-w-xl gap-4 px-6 py-12">
        <h1 className="text-lg font-semibold">Ошибка интерфейса</h1>
        <p className="font-mono text-sm break-all text-muted-foreground">{this.state.error.message}</p>
        <div>
          <Button
            onClick={() => {
              window.location.reload();
            }}
          >
            Перезагрузить окно
          </Button>
        </div>
      </div>
    );
  }
}
