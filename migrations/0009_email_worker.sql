-- Emails are sent by a worker that every copy of the service runs (crates/present-service/src/mail.rs). It takes only
-- rows that have a time here, and only the service from this version on writes one. So nothing that waited, failed or
-- was kept before this change is ever sent by it, whatever its state, and neither is what an older copy queues while
-- both versions run side by side (that copy still sends its own).
alter table email_outbox add column next_attempt_at timestamptz;
create index email_outbox_due on email_outbox (next_attempt_at) where state = 'pending' and next_attempt_at is not null;
