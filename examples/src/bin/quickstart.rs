use futures_util::StreamExt;
use yc_sdk::Sdk;
use yc_sdk_vpc::v1::NetworkClient;

#[tokio::main]
async fn main() -> yc_sdk::Result<()> {
    let folder_id = std::env::var("YC_FOLDER_ID").expect("set YC_FOLDER_ID");
    // Credentials: YC_IAM_TOKEN, YC_SERVICE_ACCOUNT_KEY_FILE or the metadata service.
    let sdk = Sdk::builder().build()?;
    let networks = NetworkClient::new(&sdk)?;
    let mut list = networks.list().folder_id(folder_id).items();
    while let Some(network) = list.next().await {
        let network = network?;
        println!("{} {}", network.id, network.name);
    }
    Ok(())
}
