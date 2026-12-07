//! Guards the byte offsets in `dbc.rs` against real devnet pool accounts.
//! Fixtures come from `scripts/fetch_fixtures.sh`.

use {
    base64::{engine::general_purpose::STANDARD, Engine},
    dbc_graduation_escrow::dbc::{self, PoolStatus},
    anchor_lang::prelude::Pubkey,
    std::str::FromStr,
};

fn load(name: &str) -> (Pubkey, Pubkey, Vec<u8>) {
    let path = format!("{}/../../fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let account = &json["account"];
    let data = STANDARD.decode(account["data"][0].as_str().unwrap()).unwrap();
    let key = Pubkey::from_str(json["pubkey"].as_str().unwrap()).unwrap();
    let owner = Pubkey::from_str(account["owner"].as_str().unwrap()).unwrap();
    (key, owner, data)
}

#[test]
fn migrated_devnet_pool_decodes_as_graduated() {
    let (key, owner, data) = load("migrated_pool");
    assert_eq!(key.to_string(), "1U6hc9wXXh72wCMsN1Fnces4ekGnw4U3qamp5K8XDd7");
    let status = dbc::parse_pool(&owner, &data).unwrap();
    assert_eq!(
        status,
        PoolStatus { quote_reserve: 85_140_000_000, is_migrated: 1, migration_progress: 3 }
    );
    assert!(status.is_graduated());
}

#[test]
fn live_devnet_pool_decodes_as_on_curve() {
    let (key, owner, data) = load("live_pool");
    assert_eq!(key.to_string(), "11iuqvcUBTL4FrqytcnJVoNgRoEh3mpDK2cLa41BV8n");
    let status = dbc::parse_pool(&owner, &data).unwrap();
    assert_eq!(status, PoolStatus { quote_reserve: 19_776_406, is_migrated: 0, migration_progress: 0 });
    assert!(status.is_on_curve());
}
