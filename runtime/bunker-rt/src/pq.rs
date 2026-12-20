//! Post-quantum signers. A `pq signer` in a `.bunker` file compiles to one of two checks, chosen by
//! `bunkerc --target`:
//!
//! **edgenet** ([`typed_signer`]). SIMD-0759 gives an ML-DSA-44 key the address
//! `create_program_address(["typed-signer", [0x01], sha256(pk), [bump]], System Program)`. It is
//! off-curve, so no Ed25519 key signs for it, and only the System Program could `invoke_signed`
//! for it, which it never does. A program can't see which scheme signed, so the signer passes a
//! 33-byte proof, `sha256(pk) ‖ bump`, at the start of the instruction data, and the program
//! re-derives the address. (Same derivation as Bunker's `bunker-pq` crate; same test vectors.)
//!
//! **mainnet** ([`vault_signer`]). SIMD-0759 isn't on mainnet, so the signer is the dev wallet of
//! a Bunker PQ vault: the "system PDA" of a Vector account (`Bnkv1…`) whose verifier is Falcon-512,
//! ML-DSA-44 or XMSS. It has no private key and signs only through Vector's Passthrough, inside a
//! transaction that carries a valid post-quantum signature. The Vector account is passed as the
//! account right after the signer.

use crate::{err, ids, AccountView, Address, BunkerError, ProgramResult};

/// First seed of every typed-signer address.
pub const TYPED_SIGNER_SEED: &[u8] = b"typed-signer";
/// SIMD-0759 scheme byte for ML-DSA-44.
pub const SCHEME_ML_DSA_44: u8 = 0x01;
/// `sha256(public key) ‖ bump`.
pub const PROOF_LEN: usize = 33;

/// The ML-DSA-44 typed-signer address that `proof` derives, or `None` if `proof` isn't 33 bytes or
/// gives no valid program address.
#[inline]
pub fn typed_signer_address(proof: &[u8]) -> Option<Address> {
    if proof.len() != PROOF_LEN {
        return None;
    }
    Address::create_program_address(
        &[TYPED_SIGNER_SEED, &[SCHEME_ML_DSA_44], &proof[..32], &proof[32..]],
        &ids::SYSTEM,
    )
    .ok()
}

/// Whether `address` is the ML-DSA-44 typed signer for `proof`.
#[inline]
pub fn is_typed_signer(address: &Address, proof: &[u8]) -> bool {
    matches!(typed_signer_address(proof), Some(derived) if &derived == address)
}

/// edgenet: `a` signed, and is the ML-DSA-44 typed signer for `proof`.
#[inline]
pub fn typed_signer(a: &AccountView, proof: &[u8]) -> ProgramResult {
    if !a.is_signer() {
        return err(BunkerError::NotSigner);
    }
    if is_typed_signer(a.address(), proof) {
        Ok(())
    } else {
        err(BunkerError::NotPqSigner)
    }
}

/// Vector account header (vector-signer `VectorAccount`, 112 bytes): nonce [0..32], seed [32..64],
/// verifier [64..96], created [96..104], bump [104], system bump [105], key length [106..108].
pub const VECTOR_HEADER_LEN: usize = 112;
const VERIFIER: usize = 64;
const SYSTEM_BUMP: usize = 105;

/// mainnet: `a` signed, and is the dev wallet (system PDA) of `vector`, a finished Vector account
/// whose verifier is post-quantum.
pub fn vault_signer(a: &AccountView, vector: &AccountView) -> ProgramResult {
    if !a.is_signer() {
        return err(BunkerError::NotSigner);
    }
    if !vector.owned_by(&ids::VECTOR) {
        return err(BunkerError::NotPqSigner);
    }
    let d = vector.try_borrow()?;
    // Shorter accounts are Vector nonce accounts. A zero nonce: the key isn't all written yet.
    if d.len() < VECTOR_HEADER_LEN || d[..32].iter().all(|&b| b == 0) {
        return err(BunkerError::NotPqSigner);
    }
    if !ids::PQ_VERIFIERS.iter().any(|v| &d[VERIFIER..VERIFIER + 32] == v.as_ref()) {
        return err(BunkerError::NotPqSigner);
    }
    match Address::create_program_address(&[vector.address().as_ref(), &[d[SYSTEM_BUMP]]], &ids::VECTOR) {
        Ok(wallet) if &wallet == a.address() => Ok(()),
        _ => err(BunkerError::NotPqSigner),
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use core::str::FromStr;
    use std::vec::Vec;

    const VECTORS: &str = include_str!("../vectors.txt");

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    fn vectors() -> Vec<(&'static str, Vec<u8>, Address)> {
        VECTORS
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| {
                let f: Vec<&str> = l.split_whitespace().collect();
                (f[0], hex(f[1]), Address::from_str(f[2]).unwrap())
            })
            .collect()
    }

    #[test]
    fn every_vector_derives_its_address() {
        let v = vectors();
        assert!(v.len() >= 4);
        for (name, proof, address) in &v {
            assert_eq!(typed_signer_address(proof).as_ref(), Some(address), "{name}");
        }
    }

    #[test]
    fn other_proofs_are_refused() {
        let v = vectors();
        for (a, _, address) in &v {
            for (b, proof, _) in &v {
                if a != b {
                    assert!(!is_typed_signer(address, proof), "{b}'s proof accepted for {a}");
                }
            }
            let (_, proof, _) = &v[0];
            let mut p = proof.clone();
            p[5] ^= 1;
            assert!(!is_typed_signer(&v[0].2, &p));
            assert!(!is_typed_signer(&v[0].2, &proof[..32]));
        }
    }
}
