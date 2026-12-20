//! Helpers for running the programs `bunkerc build` compiled (target/bunker/<name>-<target>) in
//! Mollusk. Mollusk takes each account's signer flag from the instruction, without signatures, so
//! the tests check what a program does with a signer: whether it accepts it as post-quantum.
//!
//! Run tools/test.sh, which builds the programs first.

pub use mollusk_svm::{program::keyed_account_for_system_program, result::ProgramResult, Mollusk};
pub use serde_json::Value;
pub use sha2::{Digest, Sha256};
pub use solana_account::Account;
pub use solana_address::Address;
pub use solana_instruction::{AccountMeta, Instruction};
pub use solana_program_error::ProgramError;
pub use std::str::FromStr;

pub const SYSTEM: Address = Address::new_from_array([0; 32]);
pub const VECTOR: &str = "Bnkv1vqjrLCdmNia6dnhTvr2zvGKNnx8uVTRRKpo9mBh";
pub const FALCON: &str = "BnkFpsqinQRi18vEQT5haTwWyqVwhYZundRQLp5X7yXr";
pub const MLDSA: &str = "BNkMidsHMhKJrxQs9UWbbeqMyUo8sJ69eKK7qDuGVxng";

// Built-in error codes (bunker-rt BunkerError).
pub const NOT_PQ_SIGNER: u32 = 0xB000;
pub const NOT_SIGNER: u32 = 0xB001;
pub const WRONG_OWNER: u32 = 0xB004;
pub const WRONG_SIZE: u32 = 0xB005;
pub const WRONG_TYPE: u32 = 0xB006;
pub const WRONG_SEEDS: u32 = 0xB007;
pub const HAS_ONE: u32 = 0xB008;
pub const OVERFLOW: u32 = 0xB00A;
pub const SAME_ACCOUNT: u32 = 0xB00E;
pub const BAD_DATA: u32 = 0xB00C;
pub const UNKNOWN_INSTRUCTION: u32 = 0xB00F;

pub const SOL: u64 = 1_000_000_000;

pub struct Prog {
    pub vm: Mollusk,
    pub id: Address,
    pub idl: Value,
}

pub fn load(name: &str, target: &str) -> Prog {
    let dir = format!("{}/../../target/bunker/{name}-{target}", env!("CARGO_MANIFEST_DIR"));
    let idl: Value = serde_json::from_str(
        &std::fs::read_to_string(format!("{dir}/idl.json")).unwrap_or_else(|e| panic!("{dir}/idl.json: {e}: run tools/test.sh")),
    )
    .unwrap();
    assert_eq!(idl["target"], target);
    let id = Address::from_str(idl["address"].as_str().unwrap()).unwrap();
    let vm = Mollusk::new(&id, &format!("{dir}/deploy/{name}"));
    Prog { vm, id, idl }
}

pub fn sha(b: &[u8]) -> [u8; 32] {
    Sha256::digest(b).into()
}

/// A post-quantum signer as the program sees it.
#[derive(Clone)]
pub struct Pq {
    pub address: Address,
    /// edgenet: sha256(pk) ‖ bump, at the start of the data.
    pub proof: Vec<u8>,
    /// mainnet: the Vector account (address, account) that follows the signer.
    pub vector: Option<(Address, Account)>,
}

/// An ML-DSA-44 typed signer (edgenet). The "public key hash" is any 32 bytes here: the program
/// only re-derives the address from it.
pub fn typed(seed: u8) -> Pq {
    let h = sha(&[b'k', seed]);
    let (address, bump) = Address::find_program_address(&[b"typed-signer", &[1], &h], &SYSTEM);
    let mut proof = h.to_vec();
    proof.push(bump);
    Pq { address, proof, vector: None }
}

/// The header of a Vector account: nonce, seed, verifier, created, bump, system bump, key length.
pub fn vector_data(nonce: [u8; 32], verifier: &Address, system_bump: u8) -> Vec<u8> {
    let mut d = vec![0u8; 112 + 897];
    d[..32].copy_from_slice(&nonce);
    d[64..96].copy_from_slice(verifier.as_ref());
    d[105] = system_bump;
    d[106..108].copy_from_slice(&897u16.to_le_bytes());
    d
}

/// The dev wallet of a Bunker PQ vault (mainnet): the system PDA of a Vector account.
pub fn vault_wallet(seed: u8, verifier: &str, owner: &str) -> Pq {
    let vector_id = Address::from_str(VECTOR).unwrap();
    let vector = Address::new_from_array(sha(&[b'v', seed]));
    let (address, bump) = Address::find_program_address(&[vector.as_ref()], &vector_id);
    let acct = Account {
        lamports: SOL,
        data: vector_data([7; 32], &Address::from_str(verifier).unwrap(), bump),
        owner: Address::from_str(owner).unwrap(),
        executable: false,
        rent_epoch: 0,
    };
    Pq { address, proof: Vec::new(), vector: Some((vector, acct)) }
}

/// An address on the ed25519 curve: what an ordinary wallet has.
pub fn ed25519(seed: u8) -> Address {
    (0u8..=255).map(|i| Address::new_from_array(sha(&[b'e', seed, i]))).find(|a| a.is_on_curve()).unwrap()
}

pub fn wallet(lamports: u64) -> Account {
    Account { lamports, data: vec![], owner: SYSTEM, executable: false, rent_epoch: 0 }
}

pub fn empty() -> Account {
    wallet(0)
}

/// Builds an instruction: tag, then the PQ proofs of `signers` (edgenet), then `args`.
pub struct Ix {
    pub tag: u8,
    pub metas: Vec<AccountMeta>,
    pub accounts: Vec<(Address, Account)>,
    pub proofs: Vec<u8>,
    pub args: Vec<u8>,
}

impl Ix {
    pub fn new(tag: u8) -> Self {
        Self { tag, metas: vec![], accounts: vec![], proofs: vec![], args: vec![] }
    }
    pub fn pq(mut self, s: &Pq, writable: bool, signed: bool, lamports: u64) -> Self {
        self.metas.push(AccountMeta { pubkey: s.address, is_signer: signed, is_writable: writable });
        self.accounts.push((s.address, wallet(lamports)));
        self.proofs.extend(&s.proof);
        if let Some((a, acct)) = &s.vector {
            self.metas.push(AccountMeta::new_readonly(*a, false));
            self.accounts.push((*a, acct.clone()));
        }
        self
    }
    pub fn acct(mut self, a: Address, account: Account, writable: bool, signer: bool) -> Self {
        self.metas.push(AccountMeta { pubkey: a, is_signer: signer, is_writable: writable });
        self.accounts.push((a, account));
        self
    }
    pub fn system(mut self) -> Self {
        let (a, acct) = keyed_account_for_system_program();
        self.metas.push(AccountMeta::new_readonly(a, false));
        self.accounts.push((a, acct));
        self
    }
    pub fn arg(mut self, b: &[u8]) -> Self {
        self.args.extend(b);
        self
    }
    pub fn data(&self) -> Vec<u8> {
        let mut d = vec![self.tag];
        d.extend(&self.proofs);
        d.extend(&self.args);
        d
    }
    pub fn run(&self, p: &Prog) -> mollusk_svm::result::InstructionResult {
        let ix = Instruction { program_id: p.id, accounts: self.metas.clone(), data: self.data() };
        p.vm.process_instruction(&ix, &self.accounts)
    }
}

pub fn ok(r: &mollusk_svm::result::InstructionResult) {
    assert!(matches!(r.program_result, ProgramResult::Success), "expected success, got {:?}", r.program_result);
}

pub fn fails(r: &mollusk_svm::result::InstructionResult, code: u32) {
    match &r.program_result {
        ProgramResult::Failure(ProgramError::Custom(c)) if *c == code => {}
        other => panic!("expected error {code:#x}, got {other:?}"),
    }
}

pub fn account<'a>(r: &'a mollusk_svm::result::InstructionResult, a: &Address) -> &'a Account {
    &r.resulting_accounts.iter().find(|(k, _)| k == a).unwrap().1
}

pub fn u64_at(d: &[u8], off: usize) -> u64 {
    u64::from_le_bytes(d[off..off + 8].try_into().unwrap())
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn pda(p: &Prog, seeds: &[&[u8]]) -> Address {
    Address::find_program_address(seeds, &p.id).0
}

/// The usual post-quantum signer of `target`: an ML-DSA-44 typed signer on edgenet, the dev
/// wallet of an ML-DSA-44 Bunker PQ vault on mainnet.
pub fn pq_signer(target: &str, seed: u8) -> Pq {
    match target {
        "edgenet" => typed(seed),
        "mainnet" => vault_wallet(seed, MLDSA, VECTOR),
        t => panic!("unknown target {t}"),
    }
}

/// An ordinary Ed25519 wallet posing as a pq signer: with another signer's proof on edgenet,
/// and with a real vault's Vector account on mainnet.
pub fn impostor(target: &str, seed: u8) -> Pq {
    let mut s = pq_signer(target, seed);
    s.address = ed25519(seed);
    s
}

pub const TARGETS: [&str; 2] = ["edgenet", "mainnet"];
