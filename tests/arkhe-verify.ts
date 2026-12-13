import * as anchor from '@coral-xyz/anchor';
import BN from 'bn.js';
import { Keypair, LAMPORTS_PER_SOL, PublicKey, SystemProgram } from '@solana/web3.js';
import { expect } from 'chai';

describe('arkhe_verify minimal program', () => {
  const provider = anchor.AnchorProvider.env();
  anchor.setProvider(provider);

  const program = anchor.workspace.ArkheVerify as anchor.Program;
  const [checkpointPda] = PublicKey.findProgramAddressSync(
    [Buffer.from('mmr_root')],
    program.programId
  );

  it('initializes and updates MmrRootCheckpoint for authorized signer only', async () => {
    const rootV1 = Array.from(new Uint8Array(32).fill(0x11));

    await program.methods
      .postMmrRoot(rootV1, new BN(1))
      .accounts({
        checkpoint: checkpointPda,
        authority: provider.wallet.publicKey,
        systemProgram: SystemProgram.programId,
      })
      .rpc();

    const state = await program.account.mmrRootCheckpoint.fetch(checkpointPda);
    expect(state.authority.toBase58()).to.equal(provider.wallet.publicKey.toBase58());
    expect(Array.from(state.root)).to.deep.equal(rootV1);
    expect(state.leafCount.toNumber()).to.equal(1);

    // Untrusted authority must fail
    const attacker = Keypair.generate();
    const airdropSig = await provider.connection.requestAirdrop(
      attacker.publicKey,
      LAMPORTS_PER_SOL
    );
    await provider.connection.confirmTransaction(airdropSig, 'confirmed');

    let rejected = false;
    try {
      await program.methods
        .postMmrRoot(Array.from(new Uint8Array(32).fill(0x99)), new BN(2))
        .accounts({
          checkpoint: checkpointPda,
          authority: attacker.publicKey,
          systemProgram: SystemProgram.programId,
        })
        .signers([attacker])
        .rpc();
    } catch {
      rejected = true;
    }
    expect(rejected).to.equal(true);
  });

  it('settles SOL royalty via System Program CPI and rejects zero-amount transfers', async () => {
    const recipient = Keypair.generate().publicKey;
    const recordHash = Array.from(new Uint8Array(32).fill(0xab));
    const amount = new BN(100_000_000); // 0.1 SOL

    const before = await provider.connection.getBalance(recipient, 'confirmed');

    const sig = await program.methods
      .settleRoyalty(recordHash, amount)
      .accounts({
        payer: provider.wallet.publicKey,
        recipient,
        systemProgram: SystemProgram.programId,
      })
      .rpc();

    await provider.connection.confirmTransaction(sig, 'confirmed');
    const after = await provider.connection.getBalance(recipient, 'confirmed');
    expect(after - before).to.equal(100_000_000);

    // Zero-amount must fail
    let rejectedZero = false;
    try {
      await program.methods
        .settleRoyalty(recordHash, new BN(0))
        .accounts({
          payer: provider.wallet.publicKey,
          recipient,
          systemProgram: SystemProgram.programId,
        })
        .rpc();
    } catch {
      rejectedZero = true;
    }
    expect(rejectedZero).to.equal(true);
  });
});
