import { Button } from "./button";

/** The screen after a session: what ended, why if it failed, what next
 * (and, where that is a decision, the way back). */
export function SessionEnded({
  title,
  reason,
  action,
  onAction,
  pending = false,
  back,
  onBack,
}: {
  title: string;
  reason?: string;
  action: string;
  onAction: () => void;
  pending?: boolean;
  back?: string;
  onBack?: () => void;
}) {
  return (
    <div className="flex h-dvh flex-col items-center justify-center gap-4 bg-background p-6 text-center">
      <h1 className="m-0 text-xl font-semibold tracking-tight">{title}</h1>
      {reason && (
        <p role="alert" className="m-0 max-w-[480px] text-muted-foreground">
          {reason}
        </p>
      )}
      <div className="flex flex-wrap justify-center gap-2">
        {back && (
          <Button variant="outline" onClick={onBack}>
            {back}
          </Button>
        )}
        <Button onClick={onAction} disabled={pending}>
          {action}
        </Button>
      </div>
    </div>
  );
}
