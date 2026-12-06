-- Persistent checkpoint of the outbox worker (final plan section 3.6).
--
-- A claim protects a message from a second worker; an expired claim is taken
-- over, so a crashed worker never strands a command. `next_attempt_at` keeps a
-- failure from turning into a hot retry loop.

ALTER TABLE outbox_messages
    ADD COLUMN IF NOT EXISTS claimed_by       text,
    ADD COLUMN IF NOT EXISTS claimed_at       timestamptz,
    ADD COLUMN IF NOT EXISTS claim_expires_at timestamptz,
    ADD COLUMN IF NOT EXISTS next_attempt_at  timestamptz;

CREATE INDEX IF NOT EXISTS idx_outbox_messages_claimable
    ON outbox_messages (tenant_id, created_at)
    WHERE status = 'PENDING';
