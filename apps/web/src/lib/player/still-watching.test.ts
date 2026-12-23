import { expect, it } from 'vitest';
import { Attendance } from './still-watching';

const minutes = (count: number) => count * 60_000;

it('asks after three episodes and ninety minutes without a sign of life', () => {
  const attendance = new Attendance(0);
  expect(attendance.episodeEnded(minutes(45))).toBe(false);
  expect(attendance.episodeEnded(minutes(90))).toBe(false);
  expect(attendance.episodeEnded(minutes(135))).toBe(true);
});

it('lets short cartoons run, and two long episodes too', () => {
  const cartoons = new Attendance(0);
  for (let episode = 1; episode <= 12; episode++) expect(cartoons.episodeEnded(minutes(7 * episode))).toBe(false);
  expect(cartoons.episodeEnded(minutes(91))).toBe(true);
  const long = new Attendance(0);
  expect(long.episodeEnded(minutes(80))).toBe(false);
  expect(long.episodeEnded(minutes(160))).toBe(false);
});

it('starts over as soon as someone does something', () => {
  const attendance = new Attendance(0);
  attendance.episodeEnded(minutes(45));
  attendance.episodeEnded(minutes(90));
  attendance.present(minutes(100));
  expect(attendance.episodeEnded(minutes(135))).toBe(false);
});
