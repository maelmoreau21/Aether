import { describe, expect, it } from 'vitest';
import { placeMenu } from './menu';

const view = { width: 1440, height: 900 };
const button = (top: number, left: number) => ({ top, bottom: top + 44, left, right: left + 44 });

describe('placeMenu', () => {
  it('opens under the button, right edges lined up', () => {
    expect(placeMenu(button(100, 1000), { width: 280, height: 300 }, view)).toMatchObject({ top: 150, left: 764, above: false });
  });

  it('opens above when the button is near the bottom of the screen', () => {
    const place = placeMenu(button(780, 600), { width: 280, height: 360 }, view);
    expect(place.above).toBe(true);
    expect(place.top + 360).toBeLessThan(780);
  });

  it('never leaves the screen, whatever the corner', () => {
    for (const anchor of [button(0, 0), button(856, 0), button(0, 1396), button(856, 1396)]) {
      for (const align of ['start', 'end'] as const) {
        const place = placeMenu(anchor, { width: 280, height: 400 }, view, align);
        expect(place.left).toBeGreaterThanOrEqual(0);
        expect(place.left + 280).toBeLessThanOrEqual(view.width);
        expect(place.top).toBeGreaterThanOrEqual(0);
        expect(place.top + Math.min(400, place.maxHeight)).toBeLessThanOrEqual(view.height);
      }
    }
  });

  it('scrolls inside instead of overflowing a short window', () => {
    const place = placeMenu(button(150, 300), { width: 280, height: 700 }, { width: 800, height: 420 });
    expect(place.maxHeight).toBeLessThan(420);
    expect(place.top + place.maxHeight).toBeLessThanOrEqual(420);
  });
});
