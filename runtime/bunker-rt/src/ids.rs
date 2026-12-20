//! Program addresses that `.bunker` files name (`program System`, ...) and that the PQ checks use.

use crate::Address;
use solana_address::address;

pub const SYSTEM: Address = Address::new_from_array([0; 32]);
pub const TOKEN: Address = address!("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
pub const TOKEN_2022: Address = address!("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");
pub const ASSOCIATED_TOKEN: Address = address!("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");
pub const MEMO: Address = address!("MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr");

/// Bunker's Vector deployer (mainnet), whose accounts hold post-quantum keys.
pub const VECTOR: Address = address!("Bnkv1vqjrLCdmNia6dnhTvr2zvGKNnx8uVTRRKpo9mBh");

/// Bunker's verifiers on mainnet, all post-quantum: Falcon-512, ML-DSA-44, XMSS.
pub const PQ_VERIFIERS: [Address; 3] = [
    address!("BnkFpsqinQRi18vEQT5haTwWyqVwhYZundRQLp5X7yXr"),
    address!("BNkMidsHMhKJrxQs9UWbbeqMyUo8sJ69eKK7qDuGVxng"),
    address!("BnkxT6vQa1dk2xvDspZM2Za9133QFyhLpYdWRY1JYPNQ"),
];
