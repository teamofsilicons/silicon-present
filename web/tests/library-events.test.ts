import assert from "node:assert/strict";
import { test } from "node:test";
import { watchLibrary } from "../lib/present/library-events";
import { json, mockFetch } from "./env";

/** Lets a ticket arrive: its request and the promises behind it, with the timers held still. */
const settle = async () => { for (let i = 0; i < 20; i++) await Promise.resolve(); };

test("library observers reconcile, reconnect, suspend and release their session", async t => {
  t.mock.timers.enable({ apis: ["setTimeout", "setInterval", "Date"] });
  const document = new EventTarget() as EventTarget & { hidden: boolean };
  document.hidden = false;
  class Source extends EventTarget {
    static opened: Source[] = [];
    closed = false;
    onerror?: () => void;
    constructor(readonly url: string, readonly options: unknown) { super(); Source.opened.push(this); }
    close() { this.closed = true; }
  }
  const previous = { document: globalThis.document, EventSource: globalThis.EventSource };
  Object.assign(globalThis, { document, EventSource: Source });
  t.after(() => Object.assign(globalThis, previous));
  let tickets = 0;
  const mock = mockFetch(() => json(200, { backend: "https://backend.present.example", ticket: `t${++tickets}`, writes: null }));
  t.after(mock.restore);
  let refreshes = 0;
  const stop = watchLibrary(() => refreshes++);
  await settle();
  const first = Source.opened[0]!;
  assert.equal(first.url, "https://backend.present.example/v1/library/events?ticket=t1");
  assert.equal(first.options, undefined, "no cookies go to the backend");
  assert.deepEqual([mock.calls[0]!.url, mock.calls[0]!.init.body], ["/api/ticket", '{"method":"GET","path":"/v1/library/events"}']);
  first.dispatchEvent(new Event("ready"));
  first.dispatchEvent(new Event("library"));
  t.mock.timers.tick(151);
  assert.equal(refreshes, 1, "bursts coalesce into one authorized refetch");
  first.onerror?.();
  assert.equal(first.closed, true);
  t.mock.timers.tick(2_001);
  await settle();
  assert.equal(Source.opened.length, 2);
  const replacement = Source.opened[1]!;
  assert.ok(replacement.url.endsWith("?ticket=t2"), "a ticket is used once");
  replacement.dispatchEvent(new Event("ready"));
  t.mock.timers.tick(151);
  assert.equal(refreshes, 2, "reconnect reconciles instead of replaying a stale session");
  t.mock.timers.tick(30_000);
  t.mock.timers.tick(151);
  assert.equal(refreshes, 3, "periodic reconciliation covers missed hints");
  document.hidden = true;
  document.dispatchEvent(new Event("visibilitychange"));
  assert.equal(replacement.closed, true);
  t.mock.timers.tick(60_000);
  assert.equal(Source.opened.length, 2);
  document.hidden = false;
  document.dispatchEvent(new Event("visibilitychange"));
  await settle();
  assert.equal(Source.opened.length, 3);
  stop();
  t.mock.timers.tick(60_000);
  assert.equal(Source.opened[2]!.closed, true);
  assert.equal(refreshes, 3, "unmount cancels timers and refetches");
});

test("a ticket that arrives after the view was left opens nothing", async t => {
  const document = new EventTarget() as EventTarget & { hidden: boolean };
  document.hidden = false;
  let opened = 0;
  class Source extends EventTarget { constructor() { super(); opened++; } close() {} }
  const previous = { document: globalThis.document, EventSource: globalThis.EventSource };
  Object.assign(globalThis, { document, EventSource: Source });
  t.after(() => Object.assign(globalThis, previous));
  const mock = mockFetch(() => json(200, { backend: "https://backend.present.example", ticket: "t", writes: null }));
  t.after(mock.restore);
  watchLibrary(() => {})();
  await settle();
  assert.equal(mock.calls.length, 1);
  assert.equal(opened, 0);
});
