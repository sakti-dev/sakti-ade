import { TextView } from "nsh/base";

export function ChatMarkdown(props: { markdown: string; streaming: boolean }) {
  return (
    <TextView
      markdown={props.markdown}
      options={{ html: false, images: false, streaming: props.streaming }}
      class="min-w-0 text-sm text-foreground"
      selectable
    />
  );
}
