import { colorScheme, Image } from "nsh";
import theme from "~/theme.json";

const glyphs = {
  repository: "M5 4h14v7H5zM5 13h14v7H5zM8 7.5h.01M8 16.5h.01",
  folder: "M3 6h6l2 2h10v11H3z",
  branch:
    "M6 7v10m0-2c0-4 12-2 12-8M8 5a2 2 0 1 1-4 0 2 2 0 0 1 4 0ZM8 19a2 2 0 1 1-4 0 2 2 0 0 1 4 0ZM20 5a2 2 0 1 1-4 0 2 2 0 0 1 4 0Z",
  right: "m9 6 6 6-6 6",
  plus: "M12 5v14M5 12h14",
  close: "m7 7 10 10m0-10L7 17",
};

export function ProjectGlyph(props: {
  name: keyof typeof glyphs;
  size?: number;
  tone?: "primary" | "foreground";
}) {
  const src = () => {
    const stroke = theme.cssVars[colorScheme()][props.tone ?? "muted-foreground"];
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="${glyphs[props.name]}" fill="none" stroke="${stroke}" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
    return "data:image/svg+xml," + encodeURIComponent(svg);
  };
  return (
    <Image
      accessible={false}
      src={src()}
      fadeDuration={0}
      style={{ width: props.size ?? 16, height: props.size ?? 16 }}
    />
  );
}
