#!/usr/bin/env bash
# A mainnet rehearsal for the examplescode programs, on this machine, spending nothing:
#
#   1. a local validator (Agave 4.5, what mainnet runs) with mainnet's feature set, and Bunker's
#      Vector program and its Falcon-512 / ML-DSA-44 / XMSS verifiers cloned from mainnet;
#   2. the --target mainnet builds deployed with `solana program deploy`, as on mainnet;
#   3. e2e.ts: real Falcon-512 and ML-DSA-44 Bunker PQ vaults sign every instruction through
#      Vector, and ordinary wallets are refused.
#
#   tools/mainnet-rehearsal/run.sh          (after tools/test.sh has built the programs)
#
# Needs bunker/sol installed beside this repo (its node_modules: @bunker/core, web3.js, tsx).
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$PWD
BIN=${SOLANA_BIN:-/opt/solana-4.5.0/solana-release/bin}   # Agave 4.5, as on mainnet
[ -d "$BIN" ] && export PATH=$BIN:$PATH
command -v solana-test-validator >/dev/null || { echo "run.sh: no solana-test-validator: install Agave 4.5 or set SOLANA_BIN" >&2; exit 1; }
SOL_REPO=${BUNKER_SOL:-$ROOT/../bunker/sol}
LEDGER=${LEDGER:-/var/tmp/bunkerlang-rehearsal}
RPC=http://127.0.0.1:28899
PROGRAMS="hello tipjar escrow poll config"
VECTOR=Bnkv1vqjrLCdmNia6dnhTvr2zvGKNnx8uVTRRKpo9mBh
VERIFIERS="BnkFpsqinQRi18vEQT5haTwWyqVwhYZundRQLp5X7yXr BNkMidsHMhKJrxQs9UWbbeqMyUo8sJ69eKK7qDuGVxng BnkxT6vQa1dk2xvDspZM2Za9133QFyhLpYdWRY1JYPNQ"

# The test validator's RPC and faucet listen on every interface: refuse to start without a firewall.
if ! ufw status verbose 2>/dev/null | grep -q "Status: active" || ! ufw status verbose | grep -q "deny (incoming)"; then
  echo "run.sh: the firewall isn't on with incoming traffic denied; not starting a validator" >&2
  exit 1
fi
[ -d "$SOL_REPO/node_modules/@bunker/core" ] || { echo "run.sh: no bunker/sol at $SOL_REPO (set BUNKER_SOL)" >&2; exit 1; }
[ -e node_modules ] || ln -s "$SOL_REPO/node_modules" node_modules
for p in $PROGRAMS; do
  [ -f target/bunker/$p-mainnet/deploy/$p.so ] || { echo "run.sh: build first: tools/test.sh" >&2; exit 1; }
done

clones=(--clone-upgradeable-program $VECTOR)
for v in $VERIFIERS; do clones+=(--clone-upgradeable-program "$v"); done
mkdir -p "$LEDGER"
solana-test-validator --ledger "$LEDGER/ledger" --reset --quiet \
  --bind-address 127.0.0.1 --rpc-port 28899 --faucet-port 28901 --gossip-port 28902 --dynamic-port-range 28910-28960 \
  --url mainnet-beta --clone-feature-set "${clones[@]}" >"$LEDGER/validator.out" 2>&1 &
VALIDATOR=$!
trap 'kill $VALIDATOR 2>/dev/null; wait $VALIDATOR 2>/dev/null || true' EXIT
for i in $(seq 120); do
  solana -u $RPC cluster-version >/dev/null 2>&1 && break
  kill -0 $VALIDATOR 2>/dev/null || { cat "$LEDGER/validator.out" >&2; exit 1; }
  sleep 1
done
echo "validator: $(solana -u $RPC cluster-version), mainnet feature set"

PAYER=$LEDGER/payer.json
[ -f "$PAYER" ] || solana-keygen new --no-bip39-passphrase -s -o "$PAYER" >/dev/null
S="solana -u $RPC --keypair $PAYER"
$S airdrop 100 >/dev/null
for v in $VECTOR $VERIFIERS; do
  $S program show $v >/dev/null || { echo "run.sh: $v didn't clone" >&2; exit 1; }
done
echo "cloned from mainnet: Vector + 3 verifiers"

for p in $PROGRAMS; do
  so=target/bunker/$p-mainnet/deploy/$p.so
  out=$($S program deploy --use-rpc --program-id examplescode/$p-keypair.json "$so" 2>&1) || { echo "$out" >&2; exit 1; }
  live=$(mktemp)
  $S program dump "$(solana-keygen pubkey examplescode/$p-keypair.json)" "$live" >/dev/null
  cmp -s "$live" "$so" || { echo "run.sh: $p on chain differs from $so" >&2; exit 1; }
  rm -f "$live"
  echo "deployed $p $(solana-keygen pubkey examplescode/$p-keypair.json) ($(stat -c %s "$so") B, $(sha256sum "$so" | cut -c1-16)…)"
done

"$SOL_REPO/node_modules/.bin/tsx" tools/mainnet-rehearsal/e2e.ts "$RPC" "$PAYER"
