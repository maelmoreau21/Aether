import { getContext, setContext } from 'svelte';

const KEY = Symbol('menu');
interface MenuContext { close: () => void }

/** The menu an entry sits in, so that choosing it closes the menu. */
export const provideMenu = (menu: MenuContext): void => { setContext(KEY, menu); };
export const useMenu = (): MenuContext | undefined => getContext<MenuContext | undefined>(KEY);

/** Phones get a sheet at the bottom of the screen, within reach of the thumb. */
export const SHEET_QUERY = '(max-width: 760px)';

/** The press going on has done its work: the click it ends with must not act on what is under the finger. */
export function swallowClick(): void {
  const swallow = (click: Event) => { click.preventDefault(); click.stopPropagation(); };
  addEventListener('click', swallow, { capture: true, once: true });
  const over = () => setTimeout(() => removeEventListener('click', swallow, { capture: true }), 50);
  addEventListener('pointerup', over, { capture: true, once: true });
  addEventListener('pointercancel', over, { capture: true, once: true });
}

export interface Box { top: number; bottom: number; left: number; right: number }
export interface Size { width: number; height: number }
export interface Placement { top: number; left: number; maxHeight: number; above: boolean }

const GAP = 6;
const EDGE = 12;

/**
 * Where a menu goes: under its button, or above when that side has more room, always whole on screen.
 * `end` lines its right edge up with the button's, `start` its left edge.
 */
export function placeMenu(anchor: Box, menu: Size, view: Size, align: 'start' | 'end' = 'end'): Placement {
  const below = view.height - anchor.bottom - GAP - EDGE;
  const over = anchor.top - GAP - EDGE;
  const above = menu.height > below && over > below;
  const maxHeight = Math.max(120, above ? over : below);
  const height = Math.min(menu.height, maxHeight);
  const top = above ? anchor.top - GAP - height : anchor.bottom + GAP;
  const wanted = align === 'end' ? anchor.right - menu.width : anchor.left;
  const left = Math.max(EDGE, Math.min(wanted, view.width - menu.width - EDGE));
  return { top: Math.max(EDGE, Math.min(top, view.height - height - EDGE)), left, maxHeight, above };
}
