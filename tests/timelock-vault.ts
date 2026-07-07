import * as anchor from "@coral-xyz/anchor";
import { Program, BN } from "@coral-xyz/anchor";
import { TimelockVault } from "../target/types/timelock_vault";

describe("timelock-vault", () => {
  const provider = anchor.AnchorProvider.env();
  anchor.setProvider(provider);

  const program = anchor.workspace.TimelockVault as Program<TimelockVault>;

  it("Can deposit funds into a vault!", async () => {
    const user = provider.wallet;
    const co_signer = user.publicKey;
    
    const amount = new BN(100);
    const tier = { soft: {} };
    
    const [vaultPda, vaultBump] = await anchor.web3.PublicKey.findProgramAddress(
      [Buffer.from("vault"), user.publicKey.toBuffer()],
      program.programId
    );

    const accountSize = 8 + 32 + 32 + 8 + 8 + 1 + 1 + 1 + 1 + 1;
    const rentExemption = await provider.connection.getMinimumBalanceForRentExemption(accountSize);

    const transferTx = new anchor.web3.Transaction().add(
      anchor.web3.SystemProgram.transfer({
        fromPubkey: user.publicKey,
        toPubkey: vaultPda,
        lamports: rentExemption,
      })
    );
    await provider.sendAndConfirm(transferTx);
  
    const tx = await program.methods
      .deposit(amount, tier)
      .accounts({
        vault: vaultPda,
        user: user.publicKey,
        coSigner: co_signer,
        systemProgram: anchor.web3.SystemProgram.programId,
      })
      .rpc();

    console.log("✅ Deposit transaction successful!");
    console.log("📦 Vault PDA:", vaultPda.toString());
    console.log("🔑 Vault bump:", vaultBump);
    console.log("📝 Transaction signature:", tx);
  });
});