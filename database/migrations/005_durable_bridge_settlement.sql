-- Durable settlement nonce, Wormhole VAA replay guard, and cross-chain receipt tables.

CREATE TABLE IF NOT EXISTS cctp_settlement_nonces (
    deterministic_nonce TEXT PRIMARY KEY,
    status TEXT NOT NULL CHECK (status IN ('reserved', 'settled', 'reconciliation_required')),
    work_id TEXT,
    provenance_hash TEXT,
    source_domain INTEGER,
    destination_domain INTEGER,
    cctp_nonce TEXT,
    source_tx_hash TEXT,
    message_hash TEXT,
    attestation_hex TEXT,
    solana_tx_signature TEXT,
    amount_minor_units BIGINT CHECK (amount_minor_units IS NULL OR amount_minor_units > 0),
    reserved_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    settled_at TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS cctp_settlement_nonces_work_id_idx
    ON cctp_settlement_nonces (work_id)
    WHERE work_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS wormhole_consumed_vaas (
    vaa_hash TEXT PRIMARY KEY,
    status TEXT NOT NULL CHECK (status IN ('reserved', 'settled', 'reconciliation_required')),
    deterministic_nonce TEXT UNIQUE,
    work_id TEXT,
    provenance_hash TEXT,
    emitter_chain INTEGER,
    emitter_address TEXT,
    sequence BIGINT,
    amount_minor_units BIGINT CHECK (amount_minor_units IS NULL OR amount_minor_units > 0),
    recipient TEXT,
    ntt_mode TEXT CHECK (ntt_mode IS NULL OR ntt_mode IN ('locking', 'burning')),
    solana_tx_signature TEXT,
    reserved_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    settled_at TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS wormhole_consumed_vaas_work_id_idx
    ON wormhole_consumed_vaas (work_id)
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
