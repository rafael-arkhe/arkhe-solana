BEGIN;

CREATE TABLE IF NOT EXISTS cctp_settlement_nonces (
    deterministic_nonce TEXT PRIMARY KEY,
    status TEXT NOT NULL CHECK (status IN ('reserved', 'in_flight', 'settled', 'reconciliation_required')),
    lease_expires_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    reserved_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    settled_at TIMESTAMPTZ,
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
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS cctp_settlement_nonces_status_lease_idx
    ON cctp_settlement_nonces (status, lease_expires_at);

CREATE INDEX IF NOT EXISTS cctp_settlement_nonces_status_idx
    ON cctp_settlement_nonces (status);

CREATE TABLE IF NOT EXISTS wormhole_ntt_vaas (
    vaa_hash TEXT PRIMARY KEY,
    status TEXT NOT NULL CHECK (status IN ('in_flight', 'settled', 'reconciliation_required')),
    lease_expires_at TIMESTAMPTZ NOT NULL,
    reserved_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    settled_at TIMESTAMPTZ,
    deterministic_nonce TEXT,
    work_id TEXT,
    provenance_hash TEXT,
    emitter_chain INTEGER,
    emitter_address TEXT,
    sequence BIGINT,
    amount_minor_units BIGINT,
    recipient TEXT,
    ntt_mode TEXT,
    solana_tx_signature TEXT
);

CREATE INDEX IF NOT EXISTS wormhole_ntt_vaas_status_lease_idx
    ON wormhole_ntt_vaas (status, lease_expires_at);

COMMIT;
