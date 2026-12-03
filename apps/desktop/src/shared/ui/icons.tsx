export interface IconProps {
  class?: string;
}

export const PanelLeftClose = (props: IconProps) => (
  <svg
    aria-hidden="true"
    class={props.class ?? "h-4 w-4"}
    fill="none"
    stroke="currentColor"
    stroke-linecap="round"
    stroke-linejoin="round"
    stroke-width="2"
    viewBox="0 0 24 24"
  >
    <rect height="18" rx="2" width="18" x="3" y="3" />
    <path d="M9 3v18" />
    <path d="m16 15-3-3 3-3" />
  </svg>
);

export const PanelLeftOpen = (props: IconProps) => (
  <svg
    aria-hidden="true"
    class={props.class ?? "h-4 w-4"}
    fill="none"
    stroke="currentColor"
    stroke-linecap="round"
    stroke-linejoin="round"
    stroke-width="2"
    viewBox="0 0 24 24"
  >
    <rect height="18" rx="2" width="18" x="3" y="3" />
    <path d="M9 3v18" />
    <path d="m14 9 3 3-3 3" />
  </svg>
);

export const PanelRightClose = (props: IconProps) => (
  <svg
    aria-hidden="true"
    class={props.class ?? "h-4 w-4"}
    fill="none"
    stroke="currentColor"
    stroke-linecap="round"
    stroke-linejoin="round"
    stroke-width="2"
    viewBox="0 0 24 24"
  >
    <rect height="18" rx="2" width="18" x="3" y="3" />
    <path d="M15 3v18" />
    <path d="m8 9 3 3-3 3" />
  </svg>
);

export const PanelRightOpen = (props: IconProps) => (
  <svg
    aria-hidden="true"
    class={props.class ?? "h-4 w-4"}
    fill="none"
    stroke="currentColor"
    stroke-linecap="round"
    stroke-linejoin="round"
    stroke-width="2"
    viewBox="0 0 24 24"
  >
    <rect height="18" rx="2" width="18" x="3" y="3" />
    <path d="M15 3v18" />
    <path d="m10 15-3-3 3-3" />
  </svg>
);
