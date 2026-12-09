import {
  AlertDialog,
  AlertDialogBackdrop,
  AlertDialogClose,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogTitle,
} from "@ui-sdk/solid/alert-dialog";
import { FiAlertTriangle, FiCheck } from "solid-icons/fi";
import { Show } from "solid-js";

export interface MarkDoneConfirmDialogProps {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly onConfirm: () => void;
  readonly branch?: string | null;
  readonly busy?: boolean;
}

/**
 * Confirmation dialog for `Mark Done` on an `in_review` Mission so the user
 * explicitly acknowledges that changes are not merged automatically and must be
 * merged or opened as a PR manually.
 */
export const MarkDoneConfirmDialog = (props: MarkDoneConfirmDialogProps) => (
  <AlertDialog onOpenChange={props.onOpenChange} open={props.open}>
    <AlertDialogBackdrop class="fixed inset-0 z-50 bg-black/60 backdrop-blur-[1px]" />
    <AlertDialogContent
      class="border-border bg-card text-foreground fixed top-1/2 left-1/2 z-50 flex w-[min(420px,calc(100vw-2rem))] -translate-x-1/2 -translate-y-1/2 flex-col gap-3 rounded-lg border p-4 shadow-xl outline-none"
      data-testid="mark-done-confirm-dialog"
    >
      <div class="flex items-start gap-2.5">
        <span class="bg-warning/15 text-warning mt-0.5 inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-md">
          <FiAlertTriangle aria-hidden="true" size={14} />
        </span>
        <div class="flex min-w-0 flex-1 flex-col gap-1">
          <AlertDialogTitle class="text-sm font-semibold">
            Mark Mission as Done without merging?
          </AlertDialogTitle>
          <AlertDialogDescription class="text-muted-foreground text-xs leading-relaxed">
            This will mark the Mission complete without merging{" "}
            <Show fallback="its branch" when={props.branch}>
              {(branch) => (
                <code class="border-border bg-secondary text-foreground rounded border px-1 py-0.5 font-mono text-[11px]">
                  {branch()}
                </code>
              )}
            </Show>{" "}
            into your base branch. The branch and worktree will stay intact, so
            you will need to merge or open a pull request on your own.
          </AlertDialogDescription>
        </div>
      </div>
      <div class="border-border/70 flex items-center justify-end gap-2 border-t pt-3">
        <AlertDialogClose
          class="border-border text-muted-foreground hover:bg-accent hover:text-foreground inline-flex cursor-pointer items-center rounded-md border px-3 py-1.5 text-xs font-medium transition-colors"
          data-testid="mark-done-cancel"
          disabled={props.busy}
          type="button"
        >
          Cancel
        </AlertDialogClose>
        <AlertDialogClose
          class="border-primary bg-primary hover:not-disabled:bg-primary/90 inline-flex cursor-pointer items-center gap-1.5 rounded-md border px-3 py-1.5 text-xs font-medium text-white transition-colors disabled:cursor-not-allowed disabled:opacity-60"
          data-testid="mark-done-confirm"
          disabled={props.busy}
          onClick={() => props.onConfirm()}
          type="button"
          value="confirm"
        >
          <FiCheck aria-hidden="true" size={12} />
          Mark Done Anyway
        </AlertDialogClose>
      </div>
    </AlertDialogContent>
  </AlertDialog>
);
