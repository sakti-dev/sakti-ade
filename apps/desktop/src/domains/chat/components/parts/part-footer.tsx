const formatTime = (ts: number) => new Date(ts).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
import { TbOutlineCheck, TbOutlineCopy } from "solid-icons/tb";
import { type Component, createSignal, onCleanup, Show } from "solid-js";
import { cn } from "~/shared/lib/cn";

export interface PartFooterProps {
  class?: string;
  copyText?: string;
  timestamp: number;
}

export const PartFooter: Component<PartFooterProps> = (props) => {
  const formatted = () => formatTime(props.timestamp);

  const [copied, setCopied] = createSignal(false);
  let timer: ReturnType<typeof setTimeout> | undefined;

  onCleanup(() => {
    if (timer) {
      clearTimeout(timer);
    }
  });

  const handleCopy = () => {
    const text = props.copyText;
    if (!text) {
      return;
    }
    navigator.clipboard
      .writeText(text)
      .then(() => {
        setCopied(true);
        if (timer) {
          clearTimeout(timer);
        }
        timer = setTimeout(() => setCopied(false), 2000);
      })
      .catch(() => {
        // ignore clipboard errors
      });
  };

  return (
    <div class={cn("flex items-center gap-1.5 text-muted-foreground/50 text-xs", props.class)}>
      <Show when={props.copyText}>
        <button
          class="cursor-pointer transition-colors hover:text-muted-foreground"
          data-slot="part-footer-copy"
          onClick={handleCopy}
          type="button"
        >
          <Show fallback={<TbOutlineCopy size={14} />} when={copied()}>
            <TbOutlineCheck size={14} />
          </Show>
        </button>
      </Show>
      <span>{formatted()}</span>
    </div>
  );
};
