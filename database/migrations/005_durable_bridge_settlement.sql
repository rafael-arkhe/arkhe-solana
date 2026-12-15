-- Cross-chain royalty settlement receipts and work_id indexes on bridge replay stores
-- (follows 004_bridge_replay_stores.sql).

BEGIN;

CREATE INDEX IF NOT EXISTS cctp_settlement_nonces_work_id_idx
    ON cctp_settlement_nonces (work_id)
    WHERE work_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS wormhole_ntt_vaas_work_id_idx
    ON wormhole_ntt_vaas (work_id)
    WHERE work_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS cross_chain_receipts (
    receipt_id TEXT PRIMARY KEY,
    work_id TEXT NOT NULL,
    protocol TEXT NOT NULL CHECK (protocol IN ('solana_native', 'circle_cctp', 'wormhole_ntt')),
    status TEXT NOT NULL,
    amount_minor_units BIGINT NOT NULL CHECK (amount_minor_units > 0),
    currency TEXT NOT NULL,
    solana_tx_signature TEXT NOT NULL,
    source_tx_hash TEXT,
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS cross_chain_receipts_work_id_idx
    ON cross_chain_receipts (work_id, recorded_at DESC);

CREATE UNIQUE INDEX IF NOT EXISTS cross_chain_receipts_receipt_id_idx
    ON cross_chain_receipts (receipt_id);

COMMIT;
