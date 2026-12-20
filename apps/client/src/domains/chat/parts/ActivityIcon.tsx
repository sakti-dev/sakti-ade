import { Image, token } from "nsh";
import { resolveActivityIcon } from "./activity-icons";

export function ActivityIcon(props: { name?: string | null; kind?: string; failed?: boolean }) {
  const src = () => {
    const [color, markup] = resolveActivityIcon(props.name, props.kind);
    const stroke = token(props.failed ? "destructive" : color);
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="${stroke}" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round">${markup}</svg>`;
    return "data:image/svg+xml," + encodeURIComponent(svg);
  };

  return <Image accessible={false} fadeDuration={0} class="size-4 shrink-0" src={src()} />;
}
