use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};
use yc_sdk::Sdk;
use yc_sdk_vpc::v1::NetworkClient;

#[tokio::main]
async fn main() -> yc_sdk::Result<()> {
    let folder_id = std::env::var("YC_FOLDER_ID").expect("set YC_FOLDER_ID");
    let sdk = Sdk::builder().build()?;
    let networks = NetworkClient::new(&sdk)?;
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let name = format!("yc-sdk-example-{secs}");
    let network = networks
        .create()
        .folder_id(&folder_id)
        .name(&name)
        .labels(HashMap::from([("yc-sdk-example".into(), "true".into())]))
        .send()
        .await?
        .wait()
        .await?;
    let found = networks
        .resolve_id()
        .folder_id(&folder_id)
        .name(&name)
        .send()
        .await;
    let deleted = async {
        networks
            .delete()
            .network_id(&network.id)
            .send()
            .await?
            .wait()
            .await
    }
    .await;
    assert_eq!(found?, network.id);
    deleted?;
    println!("created and deleted {}", network.id);
    Ok(())
}
