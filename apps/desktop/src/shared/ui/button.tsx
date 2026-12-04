import type { ParentProps } from "solid-js";

import { cn } from "../lib/cn";

export type ButtonVariant = "ghost" | "outline" | "primary";
export type ButtonSize = "sm" | "md" | "icon";

export type ButtonProps = ParentProps<{
  "aria-expanded"?: "true" | "false";
  "aria-label"?: string;
  class?: string;
  disabled?: boolean;
  onClick?: () => void;
  size?: ButtonSize;
  title?: string;
  type?: "button" | "submit" | "reset";
  variant?: ButtonVariant;
}>;

const VARIANT_CLASSES: Record<ButtonVariant, string> = {
  ghost:
    "bg-transparent text-muted-foreground hover:bg-accent hover:text-foreground",
  outline:
    "border border-border bg-background text-foreground hover:border-input hover:bg-secondary",
  primary: "bg-primary text-white hover:bg-primary/90",
};

const SIZE_CLASSES: Record<ButtonSize, string> = {
  sm: "h-7 px-2.5 text-xs",
  md: "h-8 px-3 text-[13px]",
  icon: "h-7 w-7 p-0",
};

export const Button = (props: ButtonProps) => (
  <button
    aria-expanded={props["aria-expanded"]}
    aria-label={props["aria-label"]}
    class={cn(
      "focus-visible:ring-ring inline-flex shrink-0 items-center justify-center rounded-md font-medium transition-colors focus-visible:ring-1 focus-visible:outline-none disabled:pointer-events-none disabled:opacity-50",
      VARIANT_CLASSES[props.variant ?? "ghost"],
      SIZE_CLASSES[props.size ?? "md"],
      props.class
    )}
    disabled={props.disabled}
    onClick={props.onClick}
    title={props.title}
    type={props.type ?? "button"}
  >
    {props.children}
  </button>
);
