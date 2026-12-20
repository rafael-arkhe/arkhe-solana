-- Unified cross-chain bridge replay protection and outbox ledger for Circle CCTP and Wormhole NTT.
-- Enforces at-most-once settlement execution across concurrent relayer workers and restarts.

CREATE TABLE IF NOT EXISTS bridge_settlement_replay (
    protocol TEXT NOT NULL CHECK (protocol IN ('circle_cctp', 'wormhole_ntt')),
    deterministic_nonce TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('in_flight', 'settled', 'dead_letter', 'reconciliation_required')),
    work_id TEXT,
    provenance_hash TEXT,
    amount_minor_units BIGINT CHECK (amount_minor_units IS NULL OR amount_minor_units > 0),
    currency TEXT,
    solana_tx_signature TEXT,
    source_tx_hash TEXT,
    receipt_payload JSONB,
    attempt_count INTEGER NOT NULL DEFAULT 1 CHECK (attempt_count >= 0),
    last_error TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    settled_at TIMESTAMPTZ,
    dead_lettered_at TIMESTAMPTZ,
    PRIMARY KEY (protocol, deterministic_nonce)
);

CREATE INDEX IF NOT EXISTS bridge_settlement_replay_work_id_idx
    ON bridge_settlement_replay (work_id, settled_at DESC)
    WHERE work_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS bridge_settlement_replay_status_idx
    ON bridge_settlement_replay (status, updated_at DESC);
