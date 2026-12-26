import { streamUrl, ticketFor, type Ticket } from "../client/direct";

const EVENTS = "/v1/library/events";

/** One receiver per mounted library view. Hints are lossy; reconcile after ready
 * and periodically, and never retain Ting's ephemeral session address. */
export function watchLibrary(refresh: () => void): () => void {
  let stopped = false;
  let source: EventSource | null = null;
  let retry: ReturnType<typeof setTimeout> | undefined;
  let refreshTimer: ReturnType<typeof setTimeout> | undefined;
  let failures = 0;
  let readyAt = 0;
  // Counts connections, so a ticket that arrives after its connection was given up is not used.
  let connection = 0;

  const reconcile = () => {
    if (stopped || document.hidden || refreshTimer) return;
    refreshTimer = setTimeout(() => { refreshTimer = undefined; if (!stopped && !document.hidden) refresh(); }, 150);
  };
  const disconnect = () => {
    connection++;
    source?.close(); source = null;
    clearTimeout(retry); retry = undefined;
  };
  const lost = () => {
    disconnect();
    if (readyAt && Date.now() - readyAt >= 60_000) failures = 0;
    const delay = Math.min(30_000, 1_000 * 2 ** Math.min(failures++, 5) * (1 + Math.random() * 0.2));
    retry = setTimeout(connect, delay);
  };
  const connect = async () => {
    if (stopped || document.hidden || source) return;
    const mine = ++connection;
    readyAt = 0;
    let to: Ticket;
    try {
      to = await ticketFor("GET", EVENTS);
    } catch {
      if (mine === connection) lost();
      return;
    }
    if (mine !== connection) return;
    const current = new EventSource(streamUrl(to, EVENTS));
    source = current;
    current.addEventListener("ready", () => {
      if (source !== current) return;
      readyAt = Date.now();
      reconcile();
    });
    current.addEventListener("library", () => { if (source === current) reconcile(); });
    current.onerror = () => { if (source === current) lost(); };
  };
  const visibility = () => {
    if (document.hidden) disconnect();
    else { reconcile(); void connect(); }
  };
  // Covers missed notifications, disabled Ting and mutations during disconnect.
  const poll = setInterval(reconcile, 30_000);
  document.addEventListener("visibilitychange", visibility);
  void connect();
  return () => {
    stopped = true;
    disconnect();
    clearTimeout(refreshTimer);
    clearInterval(poll);
    document.removeEventListener("visibilitychange", visibility);
  };
}
