//! bunker-rt: the runtime that every program compiled by `bunkerc` links.
//!
//! Generated programs call into this crate for the checks a `.bunker` file only declares:
//! - post-quantum signers ([`pq`]): an ML-DSA-44 typed signer on edgenet (SIMD-0759), or the dev
//!   wallet of a Bunker PQ vault on mainnet;
//! - typed program state: owner, size and 8-byte discriminator checks ([`state_data`]);
//! - PDA creation that still works when someone has prefunded the address ([`init_pda`]);
//! - instruction data read strictly, with nothing left over ([`Reader`]);
//! - lamport moves, system transfers, events and checked `mul_div`.
//!
//! The generated code stays short and readable because the checks live here, once.
#![no_std]

pub use pinocchio;
pub use pinocchio::{
    cpi::{Seed, Signer},
    error::ProgramError,
    sysvars::{clock::Clock, rent::Rent, Sysvar},
    AccountView, Address, ProgramResult,
};
pub use solana_address;

pub mod ids;
pub mod pq;

/// Errors raised by the checks a `.bunker` file declares. Codes from 0xB000; a program's own
/// `error` items get codes from 6000, as in Anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum BunkerError {
    /// A `pq signer` is not post-quantum: not an ML-DSA-44 typed signer (edgenet), not the dev
    /// wallet of a Bunker PQ vault (mainnet), or its proof is wrong.
    NotPqSigner = 0xB000,
    /// A signer account did not sign.
    NotSigner,
    /// An account that is written to is not writable.
    NotWritable,
    /// An account is not the one the instruction expects (`address(...)`, `program ...`).
    WrongAccount,
    /// A state account is not owned by this program.
    WrongOwner,
    /// A state account has the wrong size.
    WrongSize,
    /// A state account holds another type (its discriminator is wrong).
    WrongType,
    /// An account is not the program address its `seeds(...)` derive.
    WrongSeeds,
    /// A `has_one(field)` check failed: the account is not the one the state names.
    HasOne,
    /// An `init` account already exists.
    AlreadyInitialized,
    /// Arithmetic overflowed or underflowed, or a cast didn't fit.
    Overflow,
    /// Division by zero.
    DivideByZero,
    /// Instruction or account data is malformed, too short or too long.
    BadData,
    /// An account has fewer lamports than the move needs, or would drop below rent exemption.
    InsufficientFunds,
    /// The same account was given twice where two are needed: both sides of a move, or two state
    /// accounts of which one is written.
    SameAccount,
    /// The instruction tag is unknown.
    UnknownInstruction,
}

impl From<BunkerError> for ProgramError {
    fn from(e: BunkerError) -> Self {
        ProgramError::Custom(e as u32)
    }
}

/// `Err(BunkerError)` as a `ProgramError`, for `?`.
#[inline]
pub fn err<T>(e: BunkerError) -> Result<T, ProgramError> {
    Err(e.into())
}

// ---------------------------------------------------------------- account checks

#[inline]
pub fn signer(a: &AccountView) -> ProgramResult {
    if a.is_signer() {
        Ok(())
    } else {
        err(BunkerError::NotSigner)
    }
}

#[inline]
pub fn writable(a: &AccountView) -> ProgramResult {
    if a.is_writable() {
        Ok(())
    } else {
        err(BunkerError::NotWritable)
    }
}

/// The account is `address` (`address(...)` and `program ...` declarations).
#[inline]
pub fn is(a: &AccountView, address: &Address) -> ProgramResult {
    if a.address() == address {
        Ok(())
    } else {
        err(BunkerError::WrongAccount)
    }
}

/// A state account's data, after checking its owner, exact size and discriminator.
#[inline]
pub fn state_data<'a>(
    a: &'a AccountView,
    program: &Address,
    discriminator: &[u8; 8],
    len: usize,
) -> Result<pinocchio::account::Ref<'a, [u8]>, ProgramError> {
    if !a.owned_by(program) {
        return err(BunkerError::WrongOwner);
    }
    let d = a.try_borrow()?;
    if d.len() != len {
        return err(BunkerError::WrongSize);
    }
    if &d[..8] != discriminator {
        return err(BunkerError::WrongType);
    }
    Ok(d)
}

/// The PDA of `seeds` with a stored `bump` (cheap: one hash). For state accounts whose type has a
/// `bump: u8` field, which `init` fills in.
#[inline]
pub fn check_pda(a: &AccountView, seeds: &[&[u8]], bump: u8, program: &Address) -> ProgramResult {
    let b = [bump];
    let mut all: [&[u8]; 17] = [&[]; 17];
    if seeds.len() > 16 {
        return err(BunkerError::WrongSeeds);
    }
    all[..seeds.len()].copy_from_slice(seeds);
    all[seeds.len()] = &b;
    match Address::create_program_address(&all[..=seeds.len()], program) {
        Ok(expected) if &expected == a.address() => Ok(()),
        _ => err(BunkerError::WrongSeeds),
    }
}

/// The PDA of `seeds`, searching for the bump (up to 255 hashes). Returns the bump.
#[inline]
pub fn find_pda(a: &AccountView, seeds: &[&[u8]], program: &Address) -> Result<u8, ProgramError> {
    let (expected, bump) = Address::find_program_address(seeds, program);
    if &expected == a.address() {
        Ok(bump)
    } else {
        err(BunkerError::WrongSeeds)
    }
}

// ---------------------------------------------------------------- creating accounts

/// Creates `account`, the PDA that `signers` sign for, with `space` bytes, owned by `owner` and
/// rent-exempt, paid by `payer`.
///
/// A plain `CreateAccount` fails if the address already holds lamports, so anyone could block a
/// launch by sending a few lamports to its PDA first. Here a prefunded address is topped up to
/// rent exemption, then allocated and assigned, which no prefund can block.
pub fn init_pda(
    payer: &AccountView,
    account: &AccountView,
    space: usize,
    owner: &Address,
    signers: &[Signer],
) -> ProgramResult {
    if !account.owned_by(&ids::SYSTEM) || account.data_len() != 0 {
        return err(BunkerError::AlreadyInitialized);
    }
    let rent = Rent::get()?.try_minimum_balance(space)?;
    let have = account.lamports();
    if have == 0 {
        return pinocchio_system::instructions::CreateAccount {
            from: payer,
            to: account,
            lamports: rent,
            space: space as u64,
            owner,
        }
        .invoke_signed(signers);
    }
    if have < rent {
        pinocchio_system::instructions::Transfer { from: payer, to: account, lamports: rent - have }.invoke()?;
    }
    pinocchio_system::instructions::Allocate { account, space: space as u64 }.invoke_signed(signers)?;
    pinocchio_system::instructions::Assign { account, owner }.invoke_signed(signers)
}

// ---------------------------------------------------------------- moving lamports

/// A System Program transfer: `from` must have signed, or be a PDA that `signers` sign for.
#[inline]
pub fn transfer(from: &AccountView, to: &AccountView, lamports: u64, signers: &[Signer]) -> ProgramResult {
    if from.address() == to.address() {
        return err(BunkerError::SameAccount);
    }
    pinocchio_system::instructions::Transfer { from, to, lamports }.invoke_signed(signers)
}

/// Moves lamports out of an account this program owns (`pay(from, to, amount)`). `from` keeps at
/// least its rent-exempt minimum.
pub fn pay(from: &mut AccountView, to: &mut AccountView, amount: u64) -> ProgramResult {
    if from.address() == to.address() {
        return err(BunkerError::SameAccount);
    }
    let rest = from.lamports().checked_sub(amount).ok_or(BunkerError::InsufficientFunds)?;
    if rest < Rent::get()?.try_minimum_balance(from.data_len())? {
        return err(BunkerError::InsufficientFunds);
    }
    let t = to.lamports().checked_add(amount).ok_or(BunkerError::Overflow)?;
    from.set_lamports(rest);
    to.set_lamports(t);
    Ok(())
}

// ---------------------------------------------------------------- data

/// Reads little-endian values from instruction or account data, strictly: [`Reader::done`] fails
/// if bytes are left over.
pub struct Reader<'a> {
    d: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    #[inline]
    pub fn new(d: &'a [u8]) -> Self {
        Self { d, at: 0 }
    }
    #[inline]
    pub fn take(&mut self, n: usize) -> Result<&'a [u8], ProgramError> {
        let end = self.at.checked_add(n).ok_or(BunkerError::BadData)?;
        let s = self.d.get(self.at..end).ok_or(BunkerError::BadData)?;
        self.at = end;
        Ok(s)
    }
    #[inline]
    fn arr<const N: usize>(&mut self) -> Result<[u8; N], ProgramError> {
        let mut a = [0u8; N];
        a.copy_from_slice(self.take(N)?);
        Ok(a)
    }
    #[inline]
    pub fn u8(&mut self) -> Result<u8, ProgramError> {
        Ok(self.take(1)?[0])
    }
    #[inline]
    pub fn u16(&mut self) -> Result<u16, ProgramError> {
        Ok(u16::from_le_bytes(self.arr()?))
    }
    #[inline]
    pub fn u32(&mut self) -> Result<u32, ProgramError> {
        Ok(u32::from_le_bytes(self.arr()?))
    }
    #[inline]
    pub fn u64(&mut self) -> Result<u64, ProgramError> {
        Ok(u64::from_le_bytes(self.arr()?))
    }
    #[inline]
    pub fn u128(&mut self) -> Result<u128, ProgramError> {
        Ok(u128::from_le_bytes(self.arr()?))
    }
    #[inline]
    pub fn i64(&mut self) -> Result<i64, ProgramError> {
        Ok(i64::from_le_bytes(self.arr()?))
    }
    /// A bool is one byte, 0 or 1; anything else is malformed.
    #[inline]
    pub fn bool(&mut self) -> Result<bool, ProgramError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => err(BunkerError::BadData),
        }
    }
    #[inline]
    pub fn address(&mut self) -> Result<Address, ProgramError> {
        Ok(Address::new_from_array(self.arr()?))
    }
    #[inline]
    pub fn done(&self) -> ProgramResult {
        if self.at == self.d.len() {
            Ok(())
        } else {
            err(BunkerError::BadData)
        }
    }
}

/// Writes little-endian values into account data or an event buffer.
pub struct Writer<'a> {
    d: &'a mut [u8],
    at: usize,
}

impl<'a> Writer<'a> {
    #[inline]
    pub fn new(d: &'a mut [u8]) -> Self {
        Self { d, at: 0 }
    }
    #[inline]
    pub fn bytes(&mut self, x: &[u8]) -> &mut Self {
        self.d[self.at..self.at + x.len()].copy_from_slice(x);
        self.at += x.len();
        self
    }
    #[inline]
    pub fn u8(&mut self, x: u8) -> &mut Self {
        self.bytes(&[x])
    }
    #[inline]
    pub fn u16(&mut self, x: u16) -> &mut Self {
        self.bytes(&x.to_le_bytes())
    }
    #[inline]
    pub fn u32(&mut self, x: u32) -> &mut Self {
        self.bytes(&x.to_le_bytes())
    }
    #[inline]
    pub fn u64(&mut self, x: u64) -> &mut Self {
        self.bytes(&x.to_le_bytes())
    }
    #[inline]
    pub fn u128(&mut self, x: u128) -> &mut Self {
        self.bytes(&x.to_le_bytes())
    }
    #[inline]
    pub fn i64(&mut self, x: i64) -> &mut Self {
        self.bytes(&x.to_le_bytes())
    }
    #[inline]
    pub fn bool(&mut self, x: bool) -> &mut Self {
        self.bytes(&[x as u8])
    }
    #[inline]
    pub fn address(&mut self, x: &Address) -> &mut Self {
        self.bytes(x.as_ref())
    }
    #[inline]
    pub fn len(&self) -> usize {
        self.at
    }
}

// ---------------------------------------------------------------- logs

/// Logs an event: one `sol_log_data` buffer ("Program data: <base64>"), whose first 8 bytes are
/// the event's discriminator.
#[inline]
pub fn emit(data: &[u8]) {
    #[cfg(target_os = "solana")]
    unsafe {
        let fields: [&[u8]; 1] = [data];
        pinocchio::syscalls::sol_log_data(fields.as_ptr() as *const u8, 1);
    }
    #[cfg(not(target_os = "solana"))]
    let _ = data;
}

/// Logs a message ("Program log: ...").
#[inline]
pub fn log(message: &str) {
    #[cfg(target_os = "solana")]
    unsafe {
        pinocchio::syscalls::sol_log_(message.as_ptr(), message.len() as u64);
    }
    #[cfg(not(target_os = "solana"))]
    let _ = message;
}

// ---------------------------------------------------------------- math

/// `a * b / c`, rounded down, with a 128-bit intermediate.
#[inline]
pub fn mul_div(a: u64, b: u64, c: u64) -> Result<u64, ProgramError> {
    if c == 0 {
        return err(BunkerError::DivideByZero);
    }
    let q = (a as u128) * (b as u128) / (c as u128);
    u64::try_from(q).map_err(|_| BunkerError::Overflow.into())
}

/// `a * b / c`, rounded up, with a 128-bit intermediate.
#[inline]
pub fn mul_div_up(a: u64, b: u64, c: u64) -> Result<u64, ProgramError> {
    if c == 0 {
        return err(BunkerError::DivideByZero);
    }
    let p = (a as u128) * (b as u128);
    let c = c as u128;
    let q = p / c + (p % c != 0) as u128;
    u64::try_from(q).map_err(|_| BunkerError::Overflow.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mul_div_rounds() {
        assert_eq!(mul_div(10, 3, 4).unwrap(), 7);
        assert_eq!(mul_div_up(10, 3, 4).unwrap(), 8);
        assert_eq!(mul_div_up(8, 3, 4).unwrap(), 6);
        assert_eq!(mul_div(u64::MAX, u64::MAX, u64::MAX).unwrap(), u64::MAX);
        assert!(mul_div(u64::MAX, 2, 1).is_err());
        assert!(mul_div(1, 1, 0).is_err());
    }

    #[test]
    fn reader_is_strict() {
        let d = [1u8, 2, 0, 0, 0, 0, 0, 0, 0, 2];
        let mut r = Reader::new(&d);
        assert_eq!(r.u8().unwrap(), 1);
        assert_eq!(r.u64().unwrap(), 2);
        assert!(r.done().is_err());
        assert!(r.bool().is_err()); // 2 is not a bool
        let mut r = Reader::new(&d[..3]);
        assert!(r.u64().is_err());
    }
}
