import { colorScheme, Image } from "nsh";
import theme from "~/theme.json";

export function DisclosureChevron(props: {
  expanded?: boolean;
  followRow?: boolean;
  vertical?: boolean;
}) {
  const source = () => {
    const stroke = theme.cssVars[colorScheme()]["muted-foreground"];
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="m9 5 7 7-7 7" fill="none" stroke="${stroke}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
    return "data:image/svg+xml," + encodeURIComponent(svg);
  };
  return (
    <Image
      src={source()}
      fadeDuration={0}
      class={
        props.vertical
          ? "size-3 shrink-0 " + (props.expanded ? "-rotate-90" : "rotate-90")
          : `size-4 shrink-0 ${props.followRow ? "group-aria-expanded:rotate-90" : props.expanded ? "rotate-90" : ""}`
      }
    />
  );
}
