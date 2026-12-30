<script lang="ts">
  import type { Snippet } from 'svelte';
  /**
   * One setting: what it does on the left, its control on the right. `children` receives the id that ties
   * the control to its label. A checkbox is drawn as a switch, and the whole line toggles it.
   * `editor` unfolds a small form under the line, for what cannot be changed in one gesture.
   */
  let { label, hint = '', stacked = false, editor, children }: { label: string; hint?: string; stacked?: boolean; editor?: Snippet; children: Snippet<[string]> } = $props();
  const id = $props.id();
</script>

<div class={['setting-row', { stacked }]}>
  <div class="text">
    <label for={id}>{label}</label>
    {#if hint}<p>{hint}</p>{/if}
  </div>
  <div class="control">{@render children(id)}</div>
  {#if editor}<div class="editor">{@render editor()}</div>{/if}
</div>

<style>
  .setting-row { position: relative; display: flex; align-items: center; justify-content: space-between; gap: 12px 28px; min-height: 60px; padding: 12px 20px; }
  .setting-row + :global(.setting-row) { border-top: 1px solid var(--line); }
  .text { flex: 1 1 0; min-width: 0; }
  label { display: block; font-size: 15px; font-weight: 650; line-height: 1.4; }
  p { margin: 2px 0 0; max-width: 62ch; color: var(--mu); font-size: 13px; line-height: 1.5; }
  .control { display: flex; align-items: center; justify-content: flex-end; gap: 10px; flex: 0 1 auto; min-width: 0; }
  .setting-row:has(> .editor) { flex-wrap: wrap; }
  .editor { flex: 1 0 100%; min-width: 0; padding: 8px 0 10px; color: var(--mu); font-size: 14px; line-height: 1.5; }
  .editor :global(form) { display: grid; gap: 16px; max-width: 460px; }
  .editor :global(p) { margin: 0; }
  .editor :global(label) { display: grid; gap: 8px; color: var(--tx); font-size: 14px; font-weight: 700; }
  .editor :global(input:not([type='checkbox'])) { box-sizing: border-box; width: 100%; height: 44px; min-height: 44px; padding: 0 14px; border: 1px solid transparent; border-radius: var(--r-sm); background: var(--pn); color: var(--tx); font: inherit; font-size: 15px; font-weight: 500; }
  .editor :global(input:focus) { outline: none; border-color: var(--ac); }
  .editor :global(.buttons) { display: flex; flex-wrap: wrap; gap: 8px; }
  .editor :global(button), .control :global(button.action) { min-height: 42px; padding: 0 16px; border: 0; border-radius: var(--r-sm); background: var(--pn-2); color: var(--tx); font: inherit; font-size: 14px; font-weight: 700; }
  .editor :global(button:hover:not(:disabled)), .control :global(button.action:hover:not(:disabled)) { background: var(--pn-3); }
  .editor :global(button[type='submit']) { background: var(--btn); color: var(--btn-tx); }
  .editor :global(button[type='submit']:hover:not(:disabled)) { background: var(--btn); opacity: 0.9; }
  .editor :global(button:disabled) { opacity: 0.45; }
  .editor :global([role='alert']) { padding: 10px 14px; border-radius: var(--r-sm); background: var(--err-soft); color: var(--err); font-weight: 600; }

  .stacked { flex-direction: column; align-items: stretch; }
  .stacked .control { justify-content: flex-start; }

  .setting-row:has(input[type='checkbox']:not(:disabled)):hover { background: var(--pn); }
  .setting-row:has(input[type='checkbox']:not(:disabled)) label::after { content: ''; position: absolute; inset: 0; cursor: pointer; }
  .setting-row:has(input:disabled) .text { opacity: 0.5; }

  .control :global(:is(select, input:not([type='checkbox'], [type='range'], [type='color']))) {
    box-sizing: border-box; width: 300px; max-width: 100%; min-height: 42px; padding: 4px 14px; border: 1px solid transparent; border-radius: var(--r-sm);
    background-color: var(--pn); color: var(--tx); font: inherit; font-size: 14px; font-weight: 600; box-shadow: none;
  }
  .control :global(input[type='number']) { width: 110px; font-variant-numeric: tabular-nums; }
  .control :global(:is(select, input:not([type='checkbox'], [type='range'], [type='color'])):hover) { background-color: var(--pn-2); }
  .control :global(:is(select, input:not([type='checkbox'], [type='range'], [type='color'])):focus) { outline: none; border-color: var(--ac); }
  .control :global(input[type='range']) { width: 260px; max-width: 100%; accent-color: var(--ac); }
  .control :global(input[type='color']) { width: 56px; height: 38px; padding: 3px; border: 1px solid var(--line-2); border-radius: var(--radius-sm); background: none; cursor: pointer; }

  .control :global(input[type='checkbox']) {
    appearance: none; position: relative; flex: none; width: 46px; height: 28px; min-height: 28px; margin: 0; padding: 0; border: 0; border-radius: var(--r-pill);
    background: var(--pn-3); cursor: pointer; transition: background-color var(--t-fast) ease;
  }
  .control :global(input[type='checkbox']::before) {
    content: ''; position: absolute; top: 3px; left: 3px; width: 22px; height: 22px; border-radius: var(--r-pill);
    background: #fff; box-shadow: 0 1px 3px rgb(0 0 0 / 0.4); transition: transform var(--t-fast) var(--ease);
  }
  .control :global(input[type='checkbox']:checked) { background: var(--ac); }
  .control :global(input[type='checkbox']:checked::before) { transform: translateX(18px); }
  .control :global(input[type='checkbox']:focus-visible) { outline: 2px solid var(--ac); outline-offset: 3px; }

  @media (max-width: 640px) {
    .setting-row { padding: 12px 16px; }
    .setting-row:has(:global(select, input[type='range'], .value)) { flex-direction: column; align-items: stretch; }
    .setting-row:has(:global(.value)) { gap: 2px; }
    .setting-row:has(:global(.value)) .control { justify-content: flex-start; }
    /* Two buttons leave no room for the text beside them. */
    .setting-row:has(:global(button.action + button.action)) .text { flex-basis: 100%; }
    .setting-row:has(:global(button.action + button.action)) { flex-wrap: wrap; }
    .control :global(:is(select, input[type='range'])) { width: 100%; font-size: 16px; }
  }
</style>
