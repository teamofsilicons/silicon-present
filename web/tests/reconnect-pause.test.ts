import assert from "node:assert/strict";
import { test } from "node:test";
import { reconnectPause } from "../lib/live/pause";

test("the first pause is spread over 0.2 to 2 seconds, and later ones grow", () => {
  const range = (failures: number, most?: number) => [reconnectPause(failures, most, () => 0), reconnectPause(failures, most, () => 1)];
  assert.deepEqual(range(1), [200, 2_000]);
  assert.deepEqual(range(2), [2_000, 4_000]);
  assert.deepEqual(range(3), [4_000, 8_000]);
  assert.deepEqual(range(4), [5_000, 10_000]);
  assert.deepEqual(range(5_000), [5_000, 10_000]);
  assert.deepEqual(range(5_000, 30_000), [15_000, 30_000]);
});

test("pages that lose their streams together come back at different times", () => {
  const pauses = Array.from({ length: 200 }, () => reconnectPause(1));
  assert.ok(pauses.every(ms => ms >= 200 && ms <= 2_000));
  assert.ok(new Set(pauses).size > 100);
});
