#!/usr/bin/env bash
# Start a disposable household journal. Never reads the daily installation.
set -euo pipefail
set +x +a
cd "$(dirname "$0")/.."
umask 077

host=127.0.0.1
peers=127.0.0.1
browser_port=0
upload_port=0
build=1
while (( $# )); do
  case "$1" in
    --lan)
      if (( $# < 3 )); then
        echo "Usage: bash scripts/household-pilot.sh [--lan HOST_IPV4 PEER_IPV4S] [--use-build]" >&2
        exit 2
      fi
      host=$2
      peers="$host,$3"
      browser_port=38443
      upload_port=38444
      shift 3
      ;;
    --use-build) build=0; shift ;;
    *) echo "Unknown household pilot option." >&2; exit 2 ;;
  esac
done
for tool in python3 openssl; do command -v "$tool" >/dev/null; done
if (( build )); then
  bash scripts/start.sh --build-only
fi
target=${CARGO_TARGET_DIR:-target}
if [[ $target != /* ]]; then target="$PWD/backend/$target"; fi
binary="$target/debug/hindsight"
test -x "$binary"
test -s frontend/dist/index.html

pilot=$(mktemp -d /tmp/hindsight-household.XXXXXXXX)
server_pid=
firefox_pid=
cleanup() {
  if [[ -n $firefox_pid ]]; then kill "$firefox_pid" 2>/dev/null || true; fi
  if [[ -n $server_pid ]]; then kill "$server_pid" 2>/dev/null || true; fi
  wait || true
  rm -rf -- "$pilot"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

python3 - "$pilot" "$host" "$peers" <<'PY'
import datetime
import ipaddress
from pathlib import Path
import sqlite3
import sys

directory, host, peers = sys.argv[1:]
selected = ipaddress.IPv4Address(host)
clients = [ipaddress.IPv4Address(peer) for peer in peers.split(",")]
lan = [ipaddress.IPv4Network(prefix) for prefix in ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16")]
if selected.is_loopback:
    if any(not peer.is_loopback for peer in clients):
        raise SystemExit("Use loopback peers on loopback.")
elif any(not any(peer in network for network in lan) for peer in [selected, *clients]):
    raise SystemExit("Use private IPv4 addresses for the home network.")
with sqlite3.connect(Path(directory) / "fictional.sqlite") as database:
    migrations = sorted(Path("backend/migrations").glob("00[1-7]_*.sql"))
    if len(migrations) != 7:
        raise SystemExit("The fixture requires the original seven migrations.")
    for migration in migrations:
        database.executescript(migration.read_text())
    database.execute(
        "INSERT INTO days(day, note, happiness) VALUES (?, ?, ?)",
        (datetime.date.today().isoformat(), "Folded a paper kite.", 8),
    )
PY

prepared="$pilot/prepared"
"$binary" --prepare-owner-journal "$pilot/fictional.sqlite" "$prepared" sample-owner
instance=$(cat "$prepared/instance-id")
password=$(openssl rand -hex 16)
printf '%s\n%s\n' "$password" "$password" |
  "$binary" --enroll-owner-journal "$prepared" "$instance"
invite=$("$binary" --issue-household-invite "$prepared" "$instance" sample-member)

openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj '/CN=Hindsight disposable pilot CA' \
  -addext 'basicConstraints=critical,CA:TRUE,pathlen:0' \
  -addext 'keyUsage=critical,keyCertSign,cRLSign' \
  -keyout "$pilot/ca.key" -out "$pilot/pilot-ca.pem" 2>"$pilot/openssl.log"
openssl req -new -newkey rsa:2048 -nodes -subj '/CN=Hindsight disposable pilot' \
  -keyout "$pilot/server.key" -out "$pilot/server.csr" 2>"$pilot/openssl.log"
printf 'basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName=IP:%s\n' "$host" >"$pilot/leaf.cnf"
openssl x509 -req -in "$pilot/server.csr" -CA "$pilot/pilot-ca.pem" -CAkey "$pilot/ca.key" \
  -CAcreateserial -days 1 -extfile "$pilot/leaf.cnf" -out "$pilot/server.pem" 2>"$pilot/openssl.log"
rm -- "$pilot/ca.key"

"$binary" --household-pilot "$prepared" "$instance" "$pilot/server.pem" "$pilot/server.key" \
  "$host:$browser_port" "$upload_port" "$peers" >"$pilot/addresses" &
server_pid=$!
for (( check=0; check<100; check++ )); do
  if [[ $(wc -l <"$pilot/addresses") -eq 2 ]]; then break; fi
  if ! kill -0 "$server_pid" 2>/dev/null; then wait "$server_pid"; exit 1; fi
  sleep 0.1
done
mapfile -t addresses <"$pilot/addresses"
if [[ ${#addresses[@]} -ne 2 ]]; then
  echo "The household pilot did not start." >&2
  exit 1
fi
printf '\nJournal %s\nOwner login sample-owner\nOwner password %s\n\n' "${addresses[0]}" "$password"
printf 'Member login sample-member\nOne-time invitation %s\n\n' "$invite"
printf 'Public pilot trust certificate %s\n' "$pilot/pilot-ca.pem"
openssl x509 -in "$pilot/pilot-ca.pem" -noout -fingerprint -sha256
printf 'Prepared directory %s\nInstance ID %s\n' "$prepared" "$instance"
printf 'Press Ctrl+C to stop the pilot and remove the fictional journal.\n'

if command -v firefox >/dev/null && command -v certutil >/dev/null && [[ -n ${DISPLAY:-}${WAYLAND_DISPLAY:-} ]]; then
  browser="$pilot/firefox"
  mkdir "$browser"
  certutil -N --empty-password -d "sql:$browser"
  certutil -A -d "sql:$browser" -n 'Hindsight disposable pilot CA' -t 'C,,' -i "$pilot/pilot-ca.pem"
  firefox --no-remote --profile "$browser" "${addresses[0]}" >"$pilot/firefox.log" 2>&1 &
  firefox_pid=$!
else
  printf 'Open the journal address in a dedicated browser profile that trusts the public pilot certificate.\n'
fi
wait "$server_pid"
