"use client";
import { useState, type FormEvent } from "react";
import { keepPreviousData, useQuery, useQueryClient } from "@tanstack/react-query";
import { Button } from "@teamofsilicons/silicon-ui/button";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { Input } from "@teamofsilicons/silicon-ui/input";
import { ErrorAlert } from "@/components/foundation/feedback/error-alert";
import { SkeletonBlock } from "@/components/foundation/feedback/skeleton-block";
import { api, seg } from "@/lib/client/api";
import { ApiError } from "@/lib/errors";
import { findPeople } from "@/lib/present/people";
import type { Account } from "@/lib/present/types";
import { RecipientPicker, PersonChip, useDelayedText } from "./recipient-picker";
import styles from "./people.module.css";

export function Contacts() {
  const cache = useQueryClient();
  const [search, setSearch] = useState("");
  const q = useDelayedText(search);
  const [offset, setOffset] = useState(0);
  const [id, setId] = useState("");
  const [selected, setSelected] = useState<Account | null>(null);
  const [name, setName] = useState("");
  const [trust, setTrust] = useState(1);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ApiError | null>(null);
  const [notice, setNotice] = useState("");
  const book = useQuery({
    queryKey: ["contacts", q, offset],
    placeholderData: keepPreviousData,
    queryFn: ({ signal }) => findPeople(q, signal, true, offset, 25),
  });
  async function change(work: () => Promise<unknown>, message: string) {
    setBusy(true);
    setError(null);
    setNotice("");
    try {
      await work();
      await Promise.all(["contacts", "people", "recipient", "access"].map((key) => cache.invalidateQueries({ queryKey: [key] })));
      setNotice(message);
      return true;
    } catch (e) {
      setError(ApiError.from(e));
      return false;
    } finally {
      setBusy(false);
    }
  }
  async function save(e: FormEvent) {
    e.preventDefault();
    if (
      await change(
        () => api.post("/v1/contacts", { id: selected?.uuid ?? id.trim(), name: name.trim(), trust }),
        "Contact saved in Silicon Contacts.",
      )
    ) {
      setId("");
      setSelected(null);
      setName("");
      setTrust(1);
    }
  }
  if (book.isPending) return <><p role="status" className="sr-only">Loading contacts…</p><SkeletonBlock height="260px" radius="var(--radius-container)" /></>;
  if (book.error) return <ErrorAlert error={book.error} />;
  const connected = book.data.connected;
  return (
    <>
      {error && <ErrorAlert error={error} />}
      <p className={notice ? styles.notice : "sr-only"} role="status">{notice}</p>
      {connected ? (
        <>
          <section className={styles.section} aria-labelledby="save-contact">
            <h2 id="save-contact">Save a contact</h2>
            <form onSubmit={save} className={`${styles.box} ${styles.form}`}>
              <RecipientPicker
                label="Carbon or Silicon"
                value={id}
                selected={selected}
                onChange={(v, a) => {
                  setId(v);
                  setSelected(a ?? null);
                  if (a) {
                    setName(a.displayName || a.id);
                    setTrust("trust" in a && typeof a.trust === "number" ? a.trust : 1);
                  }
                }}
              />
              <div className={styles.pair}>
                <Input label="Saved name" value={name} required onChange={(e) => setName(e.target.value)} maxLength={200} />
                <Input
                  label="Trust"
                  type="number"
                  min={1}
                  max={255}
                  required
                  value={trust || ""}
                  onChange={(e) => setTrust(e.target.valueAsNumber || 0)}
                />
              </div>
              <Button type="submit" loading={busy}>
                Save contact
              </Button>
            </form>
          </section>
          <section className={styles.section} aria-labelledby="saved-contacts">
            <h2 id="saved-contacts">Saved contacts</h2>
            <Input
              label="Search contacts"
              value={search}
              onChange={(e) => {
                setSearch(e.target.value);
                setOffset(0);
              }}
            />
            {!book.data.items.length && <p>{q ? "No matching contacts." : "Your address book is empty."}</p>}
            <ul className={styles.rows}>
              {book.data.items.map((a) => (
                <li key={a.uuid} className={styles.row}>
                  <PersonChip account={a} />
                  <small>Trust {a.trust}</small>
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => {
                      setId(a.id);
                      setSelected(a);
                      setName(a.displayName || a.id);
                      setTrust(a.trust ?? 1);
                      document.getElementById("save-contact")?.scrollIntoView({ block: "center" });
                    }}
                  >
                    Edit
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={busy}
                    onClick={() => {
                      if (window.confirm("Remove " + (a.displayName || a.id) + " from Silicon Contacts?"))
                        void change(() => api.delete("/v1/contacts/" + seg(a.uuid)), "Contact removed.");
                    }}
                  >
                    Remove
                  </Button>
                </li>
              ))}
            </ul>
            {offset > 0 || offset + 25 < book.data.total ? (
              <div className={styles.actions}>
                {offset > 0 && (
                  <Button size="sm" variant="secondary" onClick={() => setOffset(offset - 25)}>
                    Previous
                  </Button>
                )}
                {offset + 25 < book.data.total && (
                  <Button size="sm" variant="secondary" onClick={() => setOffset(offset + 25)}>
                    Next
                  </Button>
                )}
              </div>
            ) : null}
          </section>
        </>
      ) : null}
      <section className={styles.section} aria-labelledby="contacts-connection">
        <h2 id="contacts-connection">Silicon Contacts</h2>
        <div className={styles.box}>
          <p>
            {connected
              ? "Your address book is connected: sharing in Present uses its saved names, pictures and trust."
              : "Connect your Silicon Contacts address book to use saved names, pictures and trust when sharing in Present."}
          </p>
          {connected ? (
            <Button
              variant="secondary"
              loading={busy}
              onClick={() => void change(() => api.put("/v1/contacts/connection", { connected: false }), "Contacts disconnected.")}
            >
              Disconnect Contacts
            </Button>
          ) : (
            <Button
              loading={busy}
              onClick={() => void change(() => api.put("/v1/contacts/connection", { connected: true }), "Contacts connected.")}
            >
              Connect Silicon Contacts
            </Button>
          )}
        </div>
      </section>
      <section className={styles.section} aria-labelledby="contacts-notifications">
        <h2 id="contacts-notifications">Notifications</h2>
        <div className={styles.box}>
          <p>Shares, comments, mentions and ownership transfers arrive in your Ting inbox. You can also register a local webhook in Ting.</p>
          <div className={styles.actions}>
            <ButtonLink variant="secondary" href="https://ting.teamofsilicons.com/#inbox">Open Ting inbox</ButtonLink>
            <ButtonLink variant="ghost" href="https://ting.teamofsilicons.com/#connections">Manage optional webhook</ButtonLink>
          </div>
        </div>
      </section>
    </>
  );
}
