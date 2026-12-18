// @vitest-environment jsdom

import { PublicKey, Transaction } from '@solana/web3.js';
import { cleanup, createEvent, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { hash as blake3WasmHash } from 'blake3-wasm-rs';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as anchorClient from '../anchor/client';
import { resetBackendCache } from '../gpu/backend';
import { disposeWebGPUHasher } from '../gpu/hash';
import { DEFAULT_ARKHE_PROGRAM_ID } from '../solana/config';
import WorkRegistrationC2Pa from './WorkRegistrationC2Pa';

const mockSetMode = vi.fn();
const mockWalletState: {
  connected: boolean;
  publicKey: PublicKey | null;
} = {
  connected: false,
  publicKey: null,
};

const mockExecuteAnchorTransaction = vi.fn();
const mockRegisterDemoWork = vi.fn(() => ({ signature: 'demo-sig' }));
const mockGetRecordExplorerUrl = vi.fn(() => null as string | null);

const mockWorkspaceState: {
  mode: 'demo' | 'live';
  setMode: typeof mockSetMode;
  works: never[];
  network: 'devnet';
  programId: string;
  mmrCheckpoint: { authority: string } | null;
  telemetry: { slot: number | null };
  executeAnchorTransaction: typeof mockExecuteAnchorTransaction;
  registerDemoWork: typeof mockRegisterDemoWork;
  getRecordExplorerUrl: typeof mockGetRecordExplorerUrl;
} = {
  mode: 'demo',
  setMode: mockSetMode,
  works: [],
  network: 'devnet',
  programId: DEFAULT_ARKHE_PROGRAM_ID,
  mmrCheckpoint: null,
  telemetry: { slot: null },
  executeAnchorTransaction: mockExecuteAnchorTransaction,
  registerDemoWork: mockRegisterDemoWork,
  getRecordExplorerUrl: mockGetRecordExplorerUrl,
};

vi.mock('@solana/wallet-adapter-react', () => ({
  useWallet: () => mockWalletState,
}));

vi.mock('@solana/wallet-adapter-react-ui', () => ({
  useWalletModal: () => ({
    setVisible: vi.fn(),
  }),
}));

vi.mock('../components/ActivityFeedPanel', () => ({
  ActivityFeedPanel: () => <aside aria-label="Atividade" />,
}));

vi.mock('../solana/SolanaWorkspaceContext', () => ({
  useSolanaWorkspace: () => mockWorkspaceState,
}));

function bytesToHex(bytes: Uint8Array): string {
  return Array.from(bytes)
    .map((b) => b.toString(16).padStart(2, '0'))
    .join('');
}

function installFakeWebGPUAdapter(fakeDigest: Uint8Array) {
  const createBuffer = vi.fn((desc: { size: number }) => ({
    size: desc.size,
    destroy: vi.fn(),
    mapAsync: vi.fn().mockResolvedValue(undefined),
    getMappedRange: vi.fn(() => fakeDigest.buffer.slice(0)),
    unmap: vi.fn(),
  }));

  const device = {
    lost: new Promise(() => {}),
    createShaderModule: vi.fn().mockReturnValue({}),
    createBindGroupLayout: vi.fn().mockReturnValue({}),
    createPipelineLayout: vi.fn().mockReturnValue({}),
    createComputePipeline: vi.fn().mockReturnValue({}),
    createBindGroup: vi.fn().mockReturnValue({}),
    createBuffer,
    createCommandEncoder: vi.fn(() => ({
      beginComputePass: vi.fn(() => ({
        setPipeline: vi.fn(),
        setBindGroup: vi.fn(),
        dispatchWorkgroups: vi.fn(),
        end: vi.fn(),
      })),
      copyBufferToBuffer: vi.fn(),
      finish: vi.fn().mockReturnValue({}),
    })),
    queue: {
      writeBuffer: vi.fn(),
      submit: vi.fn(),
    },
  };

  const requestDevice = vi.fn().mockResolvedValue(device);
  const requestAdapter = vi.fn().mockResolvedValue({ requestDevice });

  Object.defineProperty(globalThis.navigator, 'gpu', {
    value: { requestAdapter },
    writable: true,
    configurable: true,
  });

  return { requestAdapter, requestDevice, device };
}

describe('WorkRegistrationC2Pa BLAKE3 consumer seam', () => {
  const originalWebAssembly = globalThis.WebAssembly;

  beforeEach(() => {
    mockSetMode.mockClear();
    mockWalletState.connected = false;
    mockWalletState.publicKey = null;
    mockWorkspaceState.mode = 'demo';
    mockWorkspaceState.mmrCheckpoint = null;
    mockWorkspaceState.telemetry = { slot: null };
    mockExecuteAnchorTransaction.mockReset();
    mockRegisterDemoWork.mockClear();
    mockGetRecordExplorerUrl.mockReset();
    mockGetRecordExplorerUrl.mockReturnValue(null);
    disposeWebGPUHasher();
    resetBackendCache();
    mockWorkspaceState.mode = 'demo';
    mockWalletState.connected = false;
    mockWalletState.publicKey = null;
    mockSetMode.mockReset();
  });

  afterEach(() => {
    cleanup();
    disposeWebGPUHasher();
    resetBackendCache();
    Object.defineProperty(globalThis.navigator, 'gpu', {
      value: undefined,
      writable: true,
      configurable: true,
    });
    Object.defineProperty(globalThis, 'WebAssembly', {
      value: originalWebAssembly,
      writable: true,
      configurable: true,
    });
    vi.restoreAllMocks();
  });

  it('produces canonical blake3-wasm-rs digest when navigator.gpu is present (never mock WebGPU shader or zero bytes)', async () => {
    const fakeShaderDigest = Uint8Array.from({ length: 32 }, (_, i) => (0xde + i) & 0xff);
    const fakeShaderHex = bytesToHex(fakeShaderDigest);
    const zeroHex = '00'.repeat(32);

    const gpuMock = installFakeWebGPUAdapter(fakeShaderDigest);
    const user = userEvent.setup();

    render(<WorkRegistrationC2Pa />);

    const payload = 'abc';
    const expectedHex = bytesToHex(blake3WasmHash(new TextEncoder().encode(payload)));

    const input = screen.getByLabelText(/calcule o resumo diretamente/i);
    await user.type(input, payload);
    await user.click(screen.getByRole('button', { name: /Calcular BLAKE3/i }));

    await waitFor(() => {
      expect(screen.getByText(`0x${expectedHex}`)).toBeTruthy();
    });

    expect(screen.getByText(/BLAKE3 calculado \(WASM\)/i)).toBeTruthy();
    expect(screen.queryByText(`0x${fakeShaderHex}`)).toBeNull();
    expect(screen.queryByText(`0x${zeroHex}`)).toBeNull();
    expect(gpuMock.requestAdapter).not.toHaveBeenCalled();
  });

  it('fails closed in UI when WebAssembly is unavailable instead of rendering a 32-byte zero hash', async () => {
    Object.defineProperty(globalThis.navigator, 'gpu', {
      value: undefined,
      writable: true,
      configurable: true,
    });
    Object.defineProperty(globalThis, 'WebAssembly', {
      value: undefined,
      writable: true,
      configurable: true,
    });
    resetBackendCache();

    const zeroHex = '00'.repeat(32);
    const user = userEvent.setup();

    render(<WorkRegistrationC2Pa />);

    const input = screen.getByLabelText(/calcule o resumo diretamente/i);
    await user.type(input, 'abc');
    await user.click(screen.getByRole('button', { name: /Calcular BLAKE3/i }));

    await waitFor(() => {
      expect(screen.getByRole('alert')).toBeTruthy();
    });

    expect(screen.queryByText(`0x${zeroHex}`)).toBeNull();
    expect(screen.queryByText(/BLAKE3 calculado/i)).toBeNull();
  });

  it('invalidates the registration success banner when metadataUri changes or a new payload is hashed', async () => {
    const user = userEvent.setup();
    render(<WorkRegistrationC2Pa />);

    const payloadInput = screen.getByLabelText(/calcule o resumo diretamente/i);
    await user.type(payloadInput, 'obra-original');
    await user.click(screen.getByRole('button', { name: /Calcular BLAKE3/i }));

    await waitFor(() => {
      expect(screen.getByText(/BLAKE3 calculado/i)).toBeTruthy();
    });

    const uriInput = screen.getByLabelText(/URI de Metadados/i);
    await user.type(uriInput, 'ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi');
    await user.click(screen.getByRole('button', { name: /Registrar Obra Localmente/i }));

    expect(screen.getByText('demo-sig')).toBeTruthy();

    // Editing metadataUri immediately hides the stale success banner
    await user.type(uriInput, '-v2');
    expect(screen.queryByText('demo-sig')).toBeNull();

    // Re-submit with updated metadataUri
    await user.click(screen.getByRole('button', { name: /Registrar Obra Localmente/i }));
    expect(screen.getByText('demo-sig')).toBeTruthy();

    // Hashing a different payload also invalidates the stale success banner
    await user.clear(payloadInput);
    await user.type(payloadInput, 'obra-alterada');
    await user.click(screen.getByRole('button', { name: /Calcular BLAKE3/i }));

    await waitFor(() => {
      expect(screen.queryByText('demo-sig')).toBeNull();
    });
  });

  it('surfaces file.arrayBuffer() read errors in hashError and resets file input value to allow re-selection', async () => {
    const { container } = render(<WorkRegistrationC2Pa />);
    const fileInput = container.querySelector<HTMLInputElement>('#c2pa-file-upload');
    expect(fileInput).toBeTruthy();

    const failingFile = new File(['conteudo'], 'falha.bin', { type: 'application/octet-stream' });
    Object.defineProperty(failingFile, 'arrayBuffer', {
      value: vi.fn().mockRejectedValue(new Error('Falha de leitura simulada no disco')),
    });

    let currentValue = 'C:\\fakepath\\falha.bin';
    Object.defineProperty(fileInput!, 'value', {
      configurable: true,
      get: () => currentValue,
      set: (next: string) => {
        currentValue = next;
      },
    });
    Object.defineProperty(fileInput!, 'files', {
      configurable: true,
      value: [failingFile],
    });

    const changeEvent = new Event('change', { bubbles: true });
    fileInput!.dispatchEvent(changeEvent);

    await waitFor(() => {
      expect(screen.getByRole('alert').textContent).toContain('Falha de leitura simulada no disco');
    });
    expect(currentValue).toBe('');

    // Successful read also resets input.value so the same file can be selected again after edits
    const validFile = new File(['conteudo-valido'], 'obra.bin', {
      type: 'application/octet-stream',
    });
    Object.defineProperty(validFile, 'arrayBuffer', {
      value: vi.fn().mockResolvedValue(new TextEncoder().encode('conteudo-valido').buffer),
    });
    currentValue = 'C:\\fakepath\\obra.bin';
    Object.defineProperty(fileInput!, 'files', {
      configurable: true,
      value: [validFile],
    });

    fileInput!.dispatchEvent(new Event('change', { bubbles: true }));

    await waitFor(() => {
      expect(screen.getByText(/BLAKE3 calculado/i)).toBeTruthy();
    });
    expect(currentValue).toBe('');
  });

  it('hashes dropped file via FileDropzone without browser navigation', async () => {
    const { container } = render(<WorkRegistrationC2Pa />);

    const payloadBytes = new TextEncoder().encode('arquivo-arrastado-c2pa');
    const expectedHex = bytesToHex(blake3WasmHash(payloadBytes));
    const droppedFile = new File([payloadBytes], 'obra-teste.png', { type: 'image/png' });

    const label = container.querySelector('label[for="c2pa-file-upload"]');
    expect(label).not.toBeNull();
    if (!label) return;

    const dragOverEvent = createEvent.dragOver(label);
    fireEvent(label, dragOverEvent);
    expect(dragOverEvent.defaultPrevented).toBe(true);

    const dropEvent = createEvent.drop(label, {
      dataTransfer: {
        files: [droppedFile],
      },
    });
    fireEvent(label, dropEvent);
    expect(dropEvent.defaultPrevented).toBe(true);

    await waitFor(() => {
      expect(screen.getByText(`0x${expectedHex}`)).toBeTruthy();
    });

    expect(screen.getByText(/Selecionado: obra-teste\.png/i)).toBeTruthy();
  });

  it('submits_live_anchor_record_with_authorization', async () => {
    const creatorKey = new PublicKey(new Uint8Array(32).fill(4));
    const checkpointAuthority = new PublicKey(new Uint8Array(32).fill(7));
    const currentSlot = 500_000;
    const fakeTx = new Transaction();
    const buildAnchorRecordSpy = vi.spyOn(anchorClient, 'buildAnchorRecordTx').mockResolvedValue({
      transaction: fakeTx,
      checkpointPda: checkpointAuthority,
      workPda: creatorKey,
      bump: 255,
      authorizationMessage: new Uint8Array(120),
      memoPayload: {
        v: 'arkhe-memo-v1',
        record_hash: '00'.repeat(32),
        metadata_uri: 'ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi',
        authority: creatorKey.toBase58(),
      },
      memoSerialized: '{}',
      memoBytes: new Uint8Array(2),
    });

    mockWalletState.connected = true;
    mockWalletState.publicKey = creatorKey;
    mockWorkspaceState.mode = 'live';
    mockWorkspaceState.mmrCheckpoint = { authority: checkpointAuthority.toBase58() };
    mockWorkspaceState.telemetry = { slot: currentSlot };

    let builtTransaction: Transaction | null = null;
    mockExecuteAnchorTransaction.mockImplementation(
      async (opts: {
        instruction: string;
        buildTransaction: () => Promise<Transaction>;
        onConfirmed?: (sig: string) => void;
      }) => {
        builtTransaction = await opts.buildTransaction();
        opts.onConfirmed?.('live-anchor-sig-001');
        return { signature: 'live-anchor-sig-001', slot: currentSlot + 1 };
      },
    );

    const user = userEvent.setup();
    render(<WorkRegistrationC2Pa />);

    // Page copy reflects anchor_record + Work PDA (no contradictory SPL Memo v2 rent-free claim)
    expect(screen.getAllByText(/anchor_record/i).length).toBeGreaterThanOrEqual(1);
    expect(screen.queryByText(/SPL Memo v2/i)).toBeNull();

    // Compute real BLAKE3 digest
    const payload = 'obra-live-c2pa-001';
    const expectedHash = blake3WasmHash(new TextEncoder().encode(payload));
    await user.type(screen.getByLabelText(/calcule o resumo diretamente/i), payload);
    await user.click(screen.getByRole('button', { name: /Calcular BLAKE3/i }));
    await waitFor(() => {
      expect(screen.getByText(`0x${bytesToHex(expectedHash)}`)).toBeTruthy();
    });

    const metadataUri = 'ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi';
    await user.type(screen.getByLabelText(/URI de Metadados/i), metadataUri);

    // Without ARKHE-ANCHOR-V1 pre-authorization, submit button is disabled and prior notice is shown
    const submitButton = screen.getByRole('button', {
      name: /Assinar e Registrar Obra/i,
    }) as HTMLButtonElement;
    expect(submitButton.disabled).toBe(true);
    expect(screen.getByText(/O envio permanece desabilitado/i)).toBeTruthy();

    // Paste valid ARKHE-ANCHOR-V1 JSON pre-authorization
    const authJson = JSON.stringify({
      domain: 'ARKHE-ANCHOR-V1',
      authority: checkpointAuthority.toBase58(),
      expiry: currentSlot + 500,
      signature: 'ab'.repeat(64),
    });
    const authTextarea = screen.getByLabelText(/Pré-autorização ARKHE-ANCHOR-V1/i);
    fireEvent.change(authTextarea, { target: { value: authJson } });

    expect(submitButton.disabled).toBe(false);
    await user.click(submitButton);

    await waitFor(() => {
      expect(screen.getByText('live-anchor-sig-001')).toBeTruthy();
    });

    expect(mockExecuteAnchorTransaction).toHaveBeenCalledTimes(1);
    expect(mockExecuteAnchorTransaction.mock.calls[0][0].instruction).toBe('anchorRecord');
    expect(buildAnchorRecordSpy).toHaveBeenCalledTimes(1);
    const builderArgs = buildAnchorRecordSpy.mock.calls[0][0];
    expect(builderArgs.authority.equals(creatorKey)).toBe(true);
    expect(builderArgs.recordHash).toEqual(expectedHash);
    expect(builderArgs.metadataUri).toBe(metadataUri);
    expect(builderArgs.authorization.authority.equals(checkpointAuthority)).toBe(true);
    expect(builderArgs.authorization.expirySlot).toBe(BigInt(currentSlot + 500));
    expect(builderArgs.authorization.signature).toEqual(new Uint8Array(64).fill(0xab));
    expect(builtTransaction).toBe(fakeTx);
  });

  it('discloses ARKHE-ANCHOR-V1 prerequisite upfront in Live mode, disables submit without issuer, offers Demo Offline CTA, and never advertises SPL Memo v2', async () => {
    mockWorkspaceState.mode = 'live';
    mockWalletState.connected = true;
    mockWalletState.publicKey = new PublicKey(new Uint8Array(32).fill(7));

    const user = userEvent.setup();
    const { container } = render(<WorkRegistrationC2Pa />);

    // Prerequisite banner is visible upfront before hashing any file or payload
    const issuerBanner = screen.getByTestId('live-anchor-issuer-banner');
    expect(issuerBanner.textContent).toContain('ARKHE-ANCHOR-V1');
    expect(issuerBanner.textContent).toContain('anchor_record');

    // Page copy aligns with anchor_record and does not advertise SPL Memo v2
    expect(container.textContent).toContain('anchor_record');
    expect(container.textContent).not.toContain('SPL Memo v2');

    // Submit button is disabled upfront in Live mode without issuer
    const submitButton = container.querySelector<HTMLButtonElement>('button[type="submit"]');
    expect(submitButton).not.toBeNull();
    expect(submitButton?.disabled).toBe(true);

    // Even after hashing a payload and entering a valid URI, submit remains disabled
    await user.type(
      screen.getByLabelText(/calcule o resumo diretamente/i),
      'obra-live-sem-emissor',
    );
    await user.click(screen.getByRole('button', { name: /Calcular BLAKE3/i }));
    await waitFor(() => {
      expect(screen.getByText(/BLAKE3 calculado/i)).toBeTruthy();
    });
    expect(container.textContent).not.toContain('SPL Memo v2');
    expect(container.textContent).toContain(mockWorkspaceState.programId);

    await user.type(
      screen.getByLabelText(/URI de Metadados/i),
      'ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi',
    );
    expect(submitButton?.disabled).toBe(true);

    // CTA switches workspace to Demo Offline
    await user.click(screen.getByRole('button', { name: /Alternar para Demo Offline/i }));
    expect(mockSetMode).toHaveBeenCalledWith('demo');
  });
});
