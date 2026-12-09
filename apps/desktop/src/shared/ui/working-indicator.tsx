import { createUniqueId } from "solid-js";

export const WorkingIndicator = () => {
  const uid = createUniqueId();
  const baseId = `working-dot-base-${uid}`;
  const litId = `working-dot-lit-${uid}`;

  return (
    <svg
      aria-hidden="true"
      class="shrink-0"
      data-testid="working-indicator"
      height="14"
      viewBox="0 0 56 56"
      width="14"
    >
      <defs>
        <circle fill="currentColor" id={baseId} opacity="0.1" r="2.4" />
        <circle id={litId} r="3.1" />
      </defs>
      <style>{`
        .l { fill: var(--success); opacity: 0; animation: icon-04-k 2200ms cubic-bezier(0.16, 1, 0.3, 1) infinite both; }
        @keyframes icon-04-k { 0% { opacity: 0; } 8% { opacity: 1; } 36% { opacity: 0.05; } 100% { opacity: 0; } }
        @media (prefers-reduced-motion: reduce) { .l { animation: none; opacity: 0.45; } }
        .d00, .d04, .d40, .d44 { animation-delay: 880ms; }
        .d01, .d03, .d10, .d14, .d30, .d34, .d41, .d43 { animation-delay: 660ms; }
        .d02, .d11, .d13, .d20, .d24, .d31, .d33, .d42 { animation-delay: 440ms; }
        .d12, .d21, .d23, .d32 { animation-delay: 220ms; }
        .d22 { animation-delay: 0ms; }
      `}</style>
      <use href={`#${baseId}`} x="6" y="6" />
      <use href={`#${baseId}`} x="17" y="6" />
      <use href={`#${baseId}`} x="28" y="6" />
      <use href={`#${baseId}`} x="39" y="6" />
      <use href={`#${baseId}`} x="50" y="6" />
      <use href={`#${baseId}`} x="6" y="17" />
      <use href={`#${baseId}`} x="17" y="17" />
      <use href={`#${baseId}`} x="28" y="17" />
      <use href={`#${baseId}`} x="39" y="17" />
      <use href={`#${baseId}`} x="50" y="17" />
      <use href={`#${baseId}`} x="6" y="28" />
      <use href={`#${baseId}`} x="17" y="28" />
      <use href={`#${baseId}`} x="28" y="28" />
      <use href={`#${baseId}`} x="39" y="28" />
      <use href={`#${baseId}`} x="50" y="28" />
      <use href={`#${baseId}`} x="6" y="39" />
      <use href={`#${baseId}`} x="17" y="39" />
      <use href={`#${baseId}`} x="28" y="39" />
      <use href={`#${baseId}`} x="39" y="39" />
      <use href={`#${baseId}`} x="50" y="39" />
      <use href={`#${baseId}`} x="6" y="50" />
      <use href={`#${baseId}`} x="17" y="50" />
      <use href={`#${baseId}`} x="28" y="50" />
      <use href={`#${baseId}`} x="39" y="50" />
      <use href={`#${baseId}`} x="50" y="50" />
      <use class="l d00" href={`#${litId}`} x="6" y="6" />
      <use class="l d01" href={`#${litId}`} x="17" y="6" />
      <use class="l d02" href={`#${litId}`} x="28" y="6" />
      <use class="l d03" href={`#${litId}`} x="39" y="6" />
      <use class="l d04" href={`#${litId}`} x="50" y="6" />
      <use class="l d10" href={`#${litId}`} x="6" y="17" />
      <use class="l d11" href={`#${litId}`} x="17" y="17" />
      <use class="l d12" href={`#${litId}`} x="28" y="17" />
      <use class="l d13" href={`#${litId}`} x="39" y="17" />
      <use class="l d14" href={`#${litId}`} x="50" y="17" />
      <use class="l d20" href={`#${litId}`} x="6" y="28" />
      <use class="l d21" href={`#${litId}`} x="17" y="28" />
      <use class="l d22" href={`#${litId}`} x="28" y="28" />
      <use class="l d23" href={`#${litId}`} x="39" y="28" />
      <use class="l d24" href={`#${litId}`} x="50" y="28" />
      <use class="l d30" href={`#${litId}`} x="6" y="39" />
      <use class="l d31" href={`#${litId}`} x="17" y="39" />
      <use class="l d32" href={`#${litId}`} x="28" y="39" />
      <use class="l d33" href={`#${litId}`} x="39" y="39" />
      <use class="l d34" href={`#${litId}`} x="50" y="39" />
      <use class="l d40" href={`#${litId}`} x="6" y="50" />
      <use class="l d41" href={`#${litId}`} x="17" y="50" />
      <use class="l d42" href={`#${litId}`} x="28" y="50" />
      <use class="l d43" href={`#${litId}`} x="39" y="50" />
      <use class="l d44" href={`#${litId}`} x="50" y="50" />
    </svg>
  );
};
