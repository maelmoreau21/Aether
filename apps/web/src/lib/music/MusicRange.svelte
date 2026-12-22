<script lang="ts">
  /** Thin slider shared by the timeline and the volume; the thumb appears on hover and focus. */
  let { value, max, step, label, valuetext, oninput, onchange }: {
    value: number; max: number; step: number; label: string; valuetext?: string;
    oninput?: (value: number) => void; onchange?: (value: number) => void;
  } = $props();
  const fill = $derived(max > 0 ? Math.min(100, Math.max(0, (value / max) * 100)) : 0);
</script>

<input type="range" min="0" {max} {step} {value} aria-label={label} aria-valuetext={valuetext} style:--fill={`${fill}%`}
  oninput={event => oninput?.(Number(event.currentTarget.value))} onchange={event => onchange?.(Number(event.currentTarget.value))} />

<style>
  input { --rail: linear-gradient(90deg, currentColor var(--fill, 0%), var(--pn-3) var(--fill, 0%)); appearance: none; -webkit-appearance: none; flex: 1; width: 100%; min-width: 0; height: 20px; margin: 0; background: none; color: var(--tx); cursor: pointer; }
  input::-webkit-slider-runnable-track { height: 4px; border-radius: 99px; background: var(--rail); transition: height var(--t-fast) ease; }
  input::-moz-range-track { height: 4px; border-radius: 99px; background: var(--rail); }
  input::-webkit-slider-thumb { -webkit-appearance: none; width: 12px; height: 12px; margin-top: -4px; border: 0; border-radius: 50%; corner-shape: round; background: currentColor; opacity: 0; transition: opacity var(--t-fast) ease; }
  input::-moz-range-thumb { width: 12px; height: 12px; border: 0; border-radius: 50%; background: currentColor; opacity: 0; }
  input:is(:hover, :focus-visible, :active)::-webkit-slider-thumb { opacity: 1; }
  input:is(:hover, :focus-visible, :active)::-moz-range-thumb { opacity: 1; }
  input:focus-visible { outline: 2px solid var(--ac); outline-offset: 2px; border-radius: var(--radius-xs); }
  @media (pointer: coarse) { input { height: 32px; } }
</style>
