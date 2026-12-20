import { Image, token } from "nsh";

const paths = {
  codemode:
    "M3 6a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M10 6a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M17 6a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M3 18a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M10 18a2 2 0 1 0 4 0a2 2 0 1 0 -4 0M5 8v8m7-8v8m7-8v2a2 2 0 0 1 -2 2H5",
  thinking:
    "M12 18V5a3 3 0 0 1 5.9-.8 4 4 0 0 1 3.2 4.6 4 4 0 0 1-.3 6.3 4 4 0 0 1-3.6 5.8 3 3 0 0 1-5.2-2.1m0-.8V5a3 3 0 0 0-5.9-.8 4 4 0 0 0-3.2 4.6 4 4 0 0 0 .3 6.3 4 4 0 0 0 3.6 5.8A3 3 0 0 0 12 18.8M7 12c2 0 3-1 3-3m7 3c-2 0-3-1-3-3m-9 7c1-1 2-1 3-1m11 1c-1-1-2-1-3-1",
  read: "M13 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V9Zm0 0v7h7M8 13h8m-8 4h6",
  edit: "m17 4 3 3M4 20l4.5-1L20 7.5a2.1 2.1 0 0 0-3-3L5.5 16 4 20Z",
  write: "M13 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V9Zm0 0v7h7m-11 7h6m-3-3v6",
  search: "M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0Zm-2 5 6 6",
  explore: "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0ZM16 8l-2 6-6 2 2-6 6-2Z",
  command: "m4 6 6 6-6 6m9 0h7",
  other:
    "m14 7 3 3 4-4a6 6 0 0 1-7.8 7.9l-6.8 6.8a2 2 0 0 1-2.8-2.8l6.8-6.8A6 6 0 0 1 18 3.2L14 7Z",
};

export function ActivityIcon(props: { name: keyof typeof paths; failed?: boolean }) {
  return (
    <Image
      accessible={false}
      fadeDuration={0}
      class="size-4 shrink-0"
      src={
        "data:image/svg+xml," +
        encodeURIComponent(
          `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="${paths[props.name]}" fill="none" stroke="${token(props.failed ? "destructive" : "muted-foreground")}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
        )
      }
    />
  );
}
