/**
 * How long to wait before an event stream is opened again. When a copy of the service stops, all its streams end in the
 * same moment, so nobody may come back at the same time: the first pause is anywhere from 0.2 to 2 seconds, and every
 * further failure in a row doubles the longest one (up to `most`) and waits for at least half of it.
 */
export function reconnectPause(failures: number, most = 10_000, random: () => number = Math.random): number {
  const n = Math.max(1, failures);
  const longest = Math.min(most, 2_000 * 2 ** Math.min(n - 1, 10));
  const shortest = n === 1 ? 200 : longest / 2;
  return Math.round(shortest + random() * (longest - shortest));
}
