#!/usr/bin/env bash
# Refresh the two devnet DBC pool fixtures used by the tests.
# Read-only: it only fetches public account data.
set -euo pipefail
cd "$(dirname "$0")/.."

# Graduated pool: is_migrated = 1, migration_progress = 3 (CreatedPool).
solana account 1U6hc9wXXh72wCMsN1Fnces4ekGnw4U3qamp5K8XDd7 -u devnet --output json -o fixtures/migrated_pool.json
# Pool still on the curve: is_migrated = 0, migration_progress = 0 (PreBondingCurve).
solana account 11iuqvcUBTL4FrqytcnJVoNgRoEh3mpDK2cLa41BV8n -u devnet --output json -o fixtures/live_pool.json
