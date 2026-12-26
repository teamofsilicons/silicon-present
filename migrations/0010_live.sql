-- Live editing when people in one deck are connected to different copies of the service.
-- deck_updates already holds every change in order; these are the parts that used to live in one copy's memory.
-- Only adds: nothing that exists is changed.

-- The tab a change came from, so that a copy that reads it here can say so to its own listeners.
alter table deck_updates add column session text;

-- Who is in a deck right now. Postgres may empty an unlogged table after a crash, and backups leave it out: people show
-- up again with their next heartbeat. No foreign key: rows end by themselves after 30 seconds.
create unlogged table live_presence (
    deck     text not null,
    session  text not null,
    account  uuid not null,
    data     jsonb not null,
    copy     uuid not null,                      -- the copy of the service that wrote it
    seen_at  timestamptz not null default now(),
    primary key (deck, session)
);
create index live_presence_seen on live_presence (seen_at);

-- Browser tickets (tickets.rs) that were handed out and not used up. `sealed` holds the sign-in behind a ticket,
-- encrypted with a key made from the ticket's own secret. Only the secret's hash is here, so this table opens nothing.
create unlogged table browser_tickets (
    hash     bytea primary key,
    account  uuid,
    method   text,                               -- one request, once: its method and path
    path     text,
    deck     text,                               -- or: edits and presence in this deck
    sealed   bytea not null,
    made_at  timestamptz not null default clock_timestamp(),
    ends_at  timestamptz not null,
    check ((method is not null and path is not null and deck is null) or (method is null and path is null and deck is not null))
);
create index browser_tickets_account on browser_tickets (account, made_at);
create index browser_tickets_ends on browser_tickets (ends_at);
