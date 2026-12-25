<script lang="ts">
  import { tick, type Snippet } from 'svelte';
  import { t } from '../i18n';
  import { placeMenu, provideMenu, SHEET_QUERY, swallowClick } from './menu';

  /**
   * The one small menu of the application. It lives in the top layer, so no card, row or dialog can
   * cut it off: under its button on a computer, as a sheet at the bottom of the screen on a phone.
   * The button calls `toggle(event.currentTarget)` and carries `aria-haspopup` and `aria-expanded`.
   * `panel` is for contents that are a small form rather than a list of actions.
   */
  let {
    label, title, open = $bindable(false), align = 'end', width = 272, panel = false, done = false, id, class: extra = '', onclose, children
  }: {
    label: string; title?: string | null; open?: boolean; align?: 'start' | 'end'; width?: number; panel?: boolean;
    /** Adds a closing button to the sheet, for settings that apply as they are changed. */
    done?: boolean;
    id?: string; class?: string; onclose?: () => void; children: Snippet;
  } = $props();

  let element = $state.raw<HTMLDivElement>();
  let sheet = $state(false);
  let above = $state(false);
  let anchor: HTMLElement | null = null;
  let drag = $state(0), dragFrom = 0;

  provideMenu({ close: hide });

  export function toggle(target: HTMLElement) {
    if (open) hide();
    else show(target);
  }
  export function show(target: HTMLElement) {
    anchor = target;
    sheet = matchMedia(SHEET_QUERY).matches;
    drag = 0;
    open = true;
  }
  export function hide() {
    if (!open) return;
    if (element?.contains(document.activeElement)) anchor?.focus({ preventScroll: true });
    open = false;
    onclose?.();
  }

  function place() {
    if (!element || !anchor || sheet) return;
    const zoom = (element as HTMLElement & { currentCSSZoom?: number }).currentCSSZoom ?? 1;
    const from = anchor.getBoundingClientRect();
    if (from.bottom < 0 || from.top > innerHeight) { hide(); return; }
    const scrolled = element.scrollTop;
    element.style.maxHeight = '';
    const spot = placeMenu(from, { width: element.offsetWidth * zoom, height: element.offsetHeight * zoom }, { width: innerWidth, height: innerHeight }, align);
    above = spot.above;
    element.style.maxHeight = `${spot.maxHeight / zoom}px`;
    element.style.top = `${spot.top / zoom}px`;
    element.style.left = `${spot.left / zoom}px`;
    element.scrollTop = scrolled;
  }

  const entries = () => [...(element?.querySelectorAll<HTMLElement>('[role^="menuitem"]:not(:disabled)') ?? [])];

  function mounted(node: HTMLDivElement) {
    node.showPopover();
    place();
    void tick().then(() => {
      place();
      if (node.contains(document.activeElement) && document.activeElement !== node) return;
      // A list of choices opens on the current one, a list of actions on the first.
      const first = entries()[0];
      const current = first?.getAttribute('role') === 'menuitemradio' ? node.querySelector<HTMLElement>('[role="menuitemradio"][aria-checked="true"]') : null;
      (panel ? node : current ?? first ?? node).focus({ preventScroll: true });
    });
    const observer = new ResizeObserver(place);
    for (const child of node.children) observer.observe(child);
    const moved = (event: Event) => { if (!(event.target instanceof Node) || !node.contains(event.target)) place(); };
    // A press outside only closes the menu: it never also opens what lies under the finger.
    const outside = (event: PointerEvent) => {
      if (event.composedPath().includes(node)) return;
      event.preventDefault(); event.stopPropagation();
      swallowClick();
      hide();
    };
    addEventListener('pointerdown', outside, { capture: true });
    // The Back gesture of Android closes the menu before it leaves the page.
    const watcher = 'CloseWatcher' in window ? new (window as unknown as { CloseWatcher: new () => { onclose: (() => void) | null; destroy: () => void } }).CloseWatcher() : null;
    if (watcher) watcher.onclose = hide;
    addEventListener('resize', place);
    addEventListener('scroll', moved, { capture: true, passive: true });
    return () => { observer.disconnect(); watcher?.destroy(); removeEventListener('pointerdown', outside, { capture: true }); removeEventListener('resize', place); removeEventListener('scroll', moved, { capture: true }); };
  }

  function keydown(event: KeyboardEvent) {
    // A key used here goes no further: the player, the page or the dialog underneath would act on it too.
    const take = () => { event.preventDefault(); event.stopPropagation(); };
    if (event.key === 'Escape') { take(); hide(); return; }
    if (panel || event.target instanceof HTMLInputElement) return;
    if (event.key === 'Tab') { take(); hide(); return; }
    const all = entries(), at = all.indexOf(document.activeElement as HTMLElement);
    const next = event.key === 'ArrowDown' ? (at + 1) % all.length : event.key === 'ArrowUp' ? (at <= 0 ? all.length : at) - 1
      : event.key === 'Home' ? 0 : event.key === 'End' ? all.length - 1 : -1;
    if (next < 0 || !all.length) return;
    take();
    all[next].focus();
  }

  // The sheet follows the finger and goes away when pulled down.
  function grab(event: PointerEvent) { dragFrom = event.clientY; (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId); }
  function pull(event: PointerEvent) { if (dragFrom) drag = Math.max(0, event.clientY - dragFrom); }
  function drop() { dragFrom = 0; if (drag > 70) hide(); else drag = 0; }
</script>

{#if open}
  <div
    {id}
    class={['menu-layer', extra, { sheet, above, panel }]}
    popover="manual"
    role={panel ? 'dialog' : 'menu'}
    aria-label={label}
    tabindex="-1"
    data-menu-layer
    bind:this={element}
    {@attach mounted}
    onkeydown={keydown}
    style:--menu-width={`${width}px`}
    style:translate={drag ? `0 ${drag}px` : undefined}
  >
    <div class="menu-body">
      {#if sheet}
        <div class="grip" onpointerdown={grab} onpointermove={pull} onpointerup={drop} onpointercancel={drop}>
          <span class="bar" aria-hidden="true"></span>
          {#if title !== null}<strong>{title || label}</strong>{/if}
        </div>
      {/if}
      {@render children()}
      {#if sheet && done}<button type="button" class="done" onclick={hide}>{$t('menu_done')}</button>{/if}
    </div>
  </div>
{/if}

<style>
  .menu-layer {
    position: fixed; inset: 0 auto auto 0; box-sizing: border-box; margin: 0; padding: 6px;
    width: min(var(--menu-width), calc(100vw - 24px)); max-width: none; overflow-y: auto; overscroll-behavior: contain; scrollbar-width: thin;
    border: 1px solid var(--line-2); border-radius: var(--r-md); outline: none;
    background: var(--bg-3); color: var(--tx); box-shadow: var(--shadow);
    font-family: var(--font); font-size: 14px; line-height: 1.35; text-align: left; white-space: normal; pointer-events: auto; cursor: default;
    transform-origin: top; animation: menu-in var(--t-fast) var(--ease);
  }
  .above { transform-origin: bottom; }
  .panel { padding: 16px; }
  @keyframes menu-in { from { opacity: 0; transform: scale(0.97); } }

  .sheet {
    inset: auto 0 0; width: 100%; max-width: 600px; max-height: 86dvh; margin-inline: auto;
    padding: 0 10px calc(12px + env(safe-area-inset-bottom, 0px));
    border-width: 1px 0 0; border-radius: var(--r-lg) var(--r-lg) 0 0; animation-name: sheet-in; animation-duration: var(--t-med);
  }
  .sheet.panel { padding-inline: 18px; }
  .sheet.panel .grip { margin-inline: -18px; padding-inline: 18px; }
  .sheet::backdrop { background: rgb(6 8 14 / 0.6); animation: fade-in var(--t-med) ease; }
  @keyframes sheet-in { from { transform: translateY(60%); } }
  @keyframes fade-in { from { opacity: 0; } }

  .grip { position: sticky; top: 0; z-index: 1; margin: 0 -10px; padding: 10px 24px 12px; background: var(--bg-3); touch-action: none; cursor: grab; }
  .bar { display: block; width: 40px; height: 4px; margin: 0 auto 14px; border-radius: 4px; background: var(--pn-3); }
  .grip strong { display: block; overflow: hidden; font-size: 17px; font-weight: 800; letter-spacing: -0.01em; text-overflow: ellipsis; white-space: nowrap; }
  .done { width: 100%; min-height: 48px; margin-top: 18px; border: 0; border-radius: var(--r-md); background: var(--btn); color: var(--btn-tx); font: inherit; font-weight: 700; }

  .menu-body :global(hr) { height: 1px; margin: 6px 12px; border: 0; background: var(--line); }
  .menu-body :global(.menu-group) { margin: 0; padding: 8px 12px 6px; color: var(--mu); font-size: 12px; font-weight: 700; }
</style>
