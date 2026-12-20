-- Transactional PostgreSQL outbox queue for non-custodial cross-chain bridge settlement.
-- Keyed by (idempotency_key, protocol) so arkhe-provenance-mcp enqueues validated requests
-- without holding Solana signing keys, and the standalone arkhe-bridge-relayer daemon claims
-- protocol-isolated rows using FOR UPDATE SKIP LOCKED.

CREATE TABLE IF NOT EXISTS bridge_settlement_outbox (
    idempotency_key TEXT NOT NULL,
    protocol TEXT NOT NULL CHECK (protocol IN ('circle_cctp', 'wormhole_ntt')),
    status TEXT NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'in_flight', 'settled', 'dead_letter', 'reconciliation_required')),
    work_id TEXT NOT NULL,
    content_hash TEXT NOT NULL,
    evidence_hash TEXT NOT NULL,
    provenance_hash TEXT NOT NULL,
    payload JSONB NOT NULL,
    attempt_count INTEGER NOT NULL DEFAULT 0 CHECK (attempt_count >= 0),
    max_attempts INTEGER NOT NULL DEFAULT 5 CHECK (max_attempts > 0),
    last_error TEXT,
    solana_tx_signature TEXT,
    receipt_id TEXT,
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    claimed_at TIMESTAMPTZ,
    settled_at TIMESTAMPTZ,
    PRIMARY KEY (idempotency_key, protocol)
);

CREATE INDEX IF NOT EXISTS bridge_settlement_outbox_claim_idx
    ON bridge_settlement_outbox (protocol, status, next_attempt_at ASC, created_at ASC)
    WHERE status = 'queued';

CREATE INDEX IF NOT EXISTS bridge_settlement_outbox_work_id_idx
    ON bridge_settlement_outbox (work_id, created_at DESC);
