#[test]
fn compute_client_resolves_without_overrides() {
    let sdk = yc_sdk::Sdk::builder()
        .credentials(yc_sdk::iam_token("t"))
        .build()
        .unwrap();
    yc_sdk_compute::v1::InstanceClient::new(&sdk).unwrap();
}
