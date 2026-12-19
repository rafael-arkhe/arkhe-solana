// @vitest-environment jsdom

import { PublicKey, TransactionInstruction } from '@solana/web3.js';
import { cleanup, render, screen } from '@testing-library/react';
import { Buffer } from 'buffer';
import { afterEach, describe, expect, it } from 'vitest';
import { ReplicationAnchorReceiptPanel } from '../App';
import {
  assertSolanaTxPacketSize,
  buildReplicationAnchorTransaction,
  encodeReplicationAnchorReceipt,
  MAX_SOLANA_PACKET_BYTES,
  REPLICATION_ANCHOR_RECEIPT_BYTE_LEN,
  REPLICATION_ANCHOR_RECEIPT_DOMAIN,
  type ReplicationAnchorReceipt,
  ReplicationEnvelopeExceededError,
} from '../anchor/client';
import { SPL_MEMO_PROGRAM_ID } from '../solana/config';

const TEST_AUTHORITY = new PublicKey('85bCURXZaXqGuFG6iwAUVnjexm5FwNZwUj9odzUAJwaY');

function makeValidReceipt(
  overrides: Partial<ReplicationAnchorReceipt> = {},
): ReplicationAnchorReceipt {
  return {
    manifestHash: new Uint8Array(32).fill(0x1a),
    replicatorSetRoot: new Uint8Array(32).fill(0x2b),
    verdictHash: new Uint8Array(32).fill(0x3c),
    epoch: 42n,
    quorumCount: 5,
    ...overrides,
  };
}

afterEach(() => {
  cleanup();
});

describe('ReplicationAnchorReceipt compact envelope & UI', () => {
  it('encodes_replication_anchor_within_1232_byte_tx_limit', () => {
    const receipt = makeValidReceipt();
    const encoded = encodeReplicationAnchorReceipt(receipt);

    expect(encoded.byteLength).toBe(REPLICATION_ANCHOR_RECEIPT_BYTE_LEN);
    expect(new TextDecoder().decode(encoded.slice(0, 12))).toBe(REPLICATION_ANCHOR_RECEIPT_DOMAIN);

    const view = new DataView(encoded.buffer, encoded.byteOffset, encoded.byteLength);
    expect(view.getBigUint64(108, true)).toBe(42n);
    expect(view.getUint16(116, true)).toBe(5);

    const envelope = buildReplicationAnchorTransaction({
      authority: TEST_AUTHORITY,
      receipt,
    });

    const measuredBytes = assertSolanaTxPacketSize(envelope.transaction, {
      context: 'replicationAnchor',
      fallbackFeePayer: TEST_AUTHORITY,
    });
    expect(envelope.maxPacketBytes).toBe(MAX_SOLANA_PACKET_BYTES);
    expect(envelope.serializedBytes).toBe(measuredBytes);
    expect(envelope.serializedBytes).toBeGreaterThan(REPLICATION_ANCHOR_RECEIPT_BYTE_LEN);
    expect(envelope.serializedBytes).toBeLessThanOrEqual(MAX_SOLANA_PACKET_BYTES);
    expect(envelope.transaction.instructions).toHaveLength(1);
    expect(envelope.transaction.instructions[0].programId.equals(SPL_MEMO_PROGRAM_ID)).toBe(true);
    expect(new TextDecoder().decode(envelope.transaction.instructions[0].data)).toContain(
      `${REPLICATION_ANCHOR_RECEIPT_DOMAIN}:`,
    );

    render(<ReplicationAnchorReceiptPanel envelope={envelope} />);

    expect(screen.getByTestId('replication-manifest-hash').textContent).toBe('1a'.repeat(32));
    expect(screen.getByTestId('replication-set-root').textContent).toBe('2b'.repeat(32));
    expect(screen.getByTestId('replication-verdict-hash').textContent).toBe('3c'.repeat(32));
    expect(screen.getByTestId('replication-epoch').textContent).toBe('42');
    expect(screen.getByTestId('replication-quorum-count').textContent).toBe('5');
    expect(screen.getByTestId('replication-payload-bytes').textContent).toBe(
      `${REPLICATION_ANCHOR_RECEIPT_BYTE_LEN} bytes`,
    );
    expect(screen.getByTestId('replication-tx-bytes').textContent).toBe(
      `${envelope.serializedBytes} / ${MAX_SOLANA_PACKET_BYTES} bytes`,
    );
  });

  it('rejects_replication_anchor_when_tx_exceeds_1232_byte_limit', () => {
    const receipt = makeValidReceipt();
    const oversizedInstruction = new TransactionInstruction({
      programId: SPL_MEMO_PROGRAM_ID,
      keys: [{ pubkey: TEST_AUTHORITY, isSigner: true, isWritable: false }],
      data: Buffer.from('x'.repeat(1100), 'utf8'),
    });

    let capturedError: unknown = null;
    try {
      buildReplicationAnchorTransaction({
        authority: TEST_AUTHORITY,
        receipt,
        additionalInstructions: [oversizedInstruction],
      });
    } catch (err) {
      capturedError = err;
    }

    expect(capturedError).toBeInstanceOf(ReplicationEnvelopeExceededError);
    const exceeded = capturedError as ReplicationEnvelopeExceededError;
    expect(exceeded.maxPacketBytes).toBe(MAX_SOLANA_PACKET_BYTES);
    expect(exceeded.serializedBytes).toBeGreaterThan(MAX_SOLANA_PACKET_BYTES);
    expect(exceeded.message).toContain(`${MAX_SOLANA_PACKET_BYTES} bytes`);

    render(<ReplicationAnchorReceiptPanel error={exceeded} />);

    const alert = screen.getByRole('alert');
    expect(alert.textContent).toContain(`${exceeded.serializedBytes} bytes`);
    expect(alert.textContent).toContain(`${MAX_SOLANA_PACKET_BYTES} bytes`);
  });

  it('rejects_invalid_replication_receipt_fields_fail_closed', () => {
    expect(() =>
      encodeReplicationAnchorReceipt(
        makeValidReceipt({ manifestHash: new Uint8Array(16).fill(1) }),
      ),
    ).toThrow(/32 bytes/);

    expect(() =>
      encodeReplicationAnchorReceipt(makeValidReceipt({ replicatorSetRoot: new Uint8Array(32) })),
    ).toThrow(/zeros/);

    expect(() =>
      encodeReplicationAnchorReceipt(makeValidReceipt({ verdictHash: new Uint8Array(32) })),
    ).toThrow(/zeros/);

    expect(() => encodeReplicationAnchorReceipt(makeValidReceipt({ epoch: -1n }))).toThrow(/u64/);

    expect(() => encodeReplicationAnchorReceipt(makeValidReceipt({ quorumCount: 0 }))).toThrow(
      /quórum/i,
    );

    expect(() => encodeReplicationAnchorReceipt(makeValidReceipt({ quorumCount: 70_000 }))).toThrow(
      /quórum/i,
    );
  });
});
