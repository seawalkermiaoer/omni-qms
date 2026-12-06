-- Final plan section 3 item 5: an idempotency key is scoped to the tenant and
-- to the source event it was issued for.
--
-- The fingerprint already binds a key to one exact request, but naming the
-- source event lets the platform say which event a reused key was issued for
-- when it rejects and alarms on a payload mismatch.

ALTER TABLE idempotency_keys
    ADD COLUMN IF NOT EXISTS source_event_scope text;
