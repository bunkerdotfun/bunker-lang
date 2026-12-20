#!/usr/bin/env bash
# Deploys the examplescode programs (their --target <cluster> builds) to edgenet or mainnet.
# Without --yes it only prints the plan and what it costs.
#
#   tools/deploy.sh edgenet [--yes]
#       payer: keys/edgenet/deployer-ed25519.json (made and funded from the faucet);
#       upgrade authority: the ML-DSA-44 admin (tools/edgenet/e2e.ts admin), unless --authority/--final.
#   tools/deploy.sh mainnet --keypair PAYER.json (--authority ADDRESS | --final) [--yes]
#       --authority: the dev wallet of a Bunker PQ vault, so only a PQ signature (through Vector)
#       can upgrade; --final: no one can. Leaving the Ed25519 payer as authority is refused.
#
# Options: --rpc URL, --only "hello poll", --authority ADDRESS, --final,
# --price MICROLAMPORTS (priority fee per compute unit for the upload transactions; mainnet default 20000).
# Each deployed program is read back and compared byte for byte with its build. The result goes
# to deployments/<cluster>.json.
set -euo pipefail
cd "$(dirname "$0")/.."
CLUSTER=${1:-}
shift || true
YES=0 KEYPAIR="" AUTHORITY="" FINAL=0 RPC="" ONLY="hello tipjar escrow poll config" PRICE=""
while [ $# -gt 0 ]; do
  case $1 in
    --yes) YES=1 ;;
    --keypair) KEYPAIR=$2; shift ;;
    --authority) AUTHORITY=$2; shift ;;
    --final) FINAL=1 ;;
    --rpc) RPC=$2; shift ;;
    --only) ONLY=$2; shift ;;
    --price) PRICE=$2; shift ;;
    *) echo "deploy.sh: unknown option $1" >&2; exit 2 ;;
  esac
  shift
done
TSX=${TSX:-$PWD/../bunker/sol/node_modules/.bin/tsx}

case $CLUSTER in
  edgenet)
    BIN=${SOLANA_BIN_EDGENET:-${SOLANA_BIN:-/opt/solana-4.1.2/solana-release/bin}}   # Agave 4.1 deploys to edgenet with --use-rpc
    RPC=${RPC:-https://edgenet.solana.com}
    KEYPAIR=${KEYPAIR:-keys/edgenet/deployer-ed25519.json}
    if [ -z "$AUTHORITY" ] && [ $FINAL = 0 ]; then
      [ -e node_modules ] || ln -s "$PWD/../bunker/sol/node_modules" node_modules
      AUTHORITY=$("$TSX" tools/edgenet/e2e.ts admin 2>/dev/null | tail -1)
    fi
    ;;
  mainnet)
    BIN=${SOLANA_BIN_MAINNET:-${SOLANA_BIN:-/opt/solana-4.5.0/solana-release/bin}}   # Agave 4.5: what mainnet runs
    RPC=${RPC:-https://api.mainnet-beta.solana.com}
    PRICE=${PRICE:-20000}
    [ -n "$KEYPAIR" ] || { echo "deploy.sh: mainnet needs --keypair (the wallet that pays)" >&2; exit 2; }
    ;;
  *) echo "usage: tools/deploy.sh edgenet|mainnet [--yes] [--keypair F] [--authority A | --final]" >&2; exit 2 ;;
esac
[ -d "$BIN" ] && export PATH=$BIN:$PATH
command -v solana >/dev/null || { echo "deploy.sh: no solana CLI: install Agave or set SOLANA_BIN" >&2; exit 1; }
if [ -z "$AUTHORITY" ] && [ $FINAL = 0 ]; then
  echo "deploy.sh: give --authority (a PQ wallet) or --final; the payer's Ed25519 key won't be left as upgrade authority" >&2
  exit 2
fi

# Rent: (128 + bytes) * 3480 lamports/byte-year * 2 years, for the program data (45 + .so) and
# the program account (36).
rent() { echo $(( (128 + $1) * 6960 )); }
total=0 biggest=0
echo "deploy to $CLUSTER ($RPC)"
for p in $ONLY; do
  so=target/bunker/$p-$CLUSTER/deploy/$p.so
  [ -f "$so" ] || { echo "deploy.sh: no $so: run tools/test.sh" >&2; exit 1; }
  size=$(stat -c %s "$so")
  r=$(( $(rent $((45 + size))) + $(rent 36) ))
  total=$((total + r)); [ $r -gt $biggest ] && biggest=$r
  printf "  %-7s %s  %6d B  rent %s SOL  sha256 %s…\n" "$p" "$(solana-keygen pubkey examplescode/$p-keypair.json)" "$size" \
    "$(awk "BEGIN{printf \"%.4f\", $r/1e9}")" "$(sha256sum "$so" | cut -c1-16)"
done
echo "  total rent $(awk "BEGIN{printf \"%.4f\", $total/1e9}") SOL (comes back if the programs are closed); the payer also needs"
echo "  $(awk "BEGIN{printf \"%.4f\", $biggest/1e9}") SOL more while a buffer is written, plus fees"
if [ $FINAL = 1 ]; then echo "  upgrade authority: none (--final)"; else echo "  upgrade authority: $AUTHORITY"; fi
[ $YES = 1 ] || { echo "dry run: add --yes to deploy"; exit 0; }

if [ "$CLUSTER" = edgenet ]; then
  mkdir -p keys/edgenet && chmod 700 keys/edgenet
  [ -f "$KEYPAIR" ] || solana-keygen new --no-bip39-passphrase -s -o "$KEYPAIR" >/dev/null
fi
S="solana -u $RPC --keypair $KEYPAIR"
need=$(( total + biggest + 50000000 ))
have=$($S balance --lamports | awk '{print $1}')
if [ "$have" -lt "$need" ]; then
  if [ "$CLUSTER" = edgenet ]; then $S airdrop 20 >/dev/null
  else echo "deploy.sh: $($S address) has $have lamports, needs about $need" >&2; exit 1; fi
fi

mkdir -p deployments
for p in $ONLY; do
  so=target/bunker/$p-$CLUSTER/deploy/$p.so
  id=$(solana-keygen pubkey examplescode/$p-keypair.json)
  if $S program show "$id" >/dev/null 2>&1; then
    echo "$p: already deployed at $id; not touching it (upgrade it with its authority)"
    continue
  fi
  $S program deploy --use-rpc ${PRICE:+--with-compute-unit-price $PRICE} --max-sign-attempts 50 --program-id examplescode/$p-keypair.json "$so"
  live=$(mktemp)
  $S program dump "$id" "$live" >/dev/null
  cmp -s "$live" "$so" || { echo "deploy.sh: $p on chain differs from $so" >&2; exit 1; }
  rm -f "$live"
  if [ $FINAL = 1 ]; then $S program set-upgrade-authority "$id" --final
  else $S program set-upgrade-authority "$id" --new-upgrade-authority "$AUTHORITY" --skip-new-upgrade-authority-signer-check; fi
  shown=$($S program show "$id")
  python3 - "$CLUSTER" "$p" "$id" "$so" "$shown" <<'EOF'
import hashlib, json, os, re, sys, datetime
cluster, name, pid, so, shown = sys.argv[1:]
path = f"deployments/{cluster}.json"
d = json.load(open(path)) if os.path.exists(path) else {}
f = lambda k: (re.search(rf"{k}: (\S+)", shown) or [None, None])[1]
d[name] = {"program_id": pid, "sha256": hashlib.sha256(open(so, "rb").read()).hexdigest(), "bytes": os.path.getsize(so),
           "authority": f("Authority"), "deployed_slot": f("Last Deployed In Slot"), "source": f"examplescode/{name}.bunker",
           "target": cluster, "at": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")}
json.dump(d, open(path, "w"), indent=2); open(path, "a").write("\n")
EOF
  echo "$p: deployed at $id, upgrade authority $(grep -o 'Authority: .*' <<<"$shown" | cut -d' ' -f2)"
done
echo "recorded in deployments/$CLUSTER.json"
