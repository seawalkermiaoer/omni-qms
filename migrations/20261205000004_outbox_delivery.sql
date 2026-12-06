-- Bounded outbox delivery: a dead letter keeps the last failure and the moment
-- the bound was exhausted, so a failure is never hidden behind unlimited retries.

ALTER TABLE outbox_messages
    ADD COLUMN IF NOT EXISTS last_error text,
    ADD COLUMN IF NOT EXISTS dead_lettered_at timestamptz;
