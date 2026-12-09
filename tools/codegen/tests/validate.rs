//! `Validate` on real generated code: `yc-sdk-compute` from cloudapi.

use yc_sdk::__private::Validate;
use yc_sdk::Error;
use yc_sdk_compute::v1::instancegroup::{
    AllocationPolicy, CreateInstanceGroupRequest, DeployPolicy, InstanceTemplate, ResourcesSpec,
    ScalePolicy,
};

fn valid() -> CreateInstanceGroupRequest {
    CreateInstanceGroupRequest {
        folder_id: "b1g-folder".into(),
        service_account_id: "aje-account".into(),
        instance_template: Some(InstanceTemplate {
            platform_id: "standard-v3".into(),
            resources_spec: Some(ResourcesSpec {
                memory: 2 << 30,
                cores: 2,
                ..Default::default()
            }),
            ..Default::default()
        }),
        scale_policy: Some(ScalePolicy::default()),
        deploy_policy: Some(DeployPolicy::default()),
        allocation_policy: Some(AllocationPolicy::default()),
        ..Default::default()
    }
}

fn missing(request: &CreateInstanceGroupRequest) -> (&'static str, &'static str) {
    match request.validate() {
        Err(Error::MissingRequiredField { message, field }) => (message, field),
        other => panic!("expected MissingRequiredField, got {other:?}"),
    }
}

#[test]
fn filled_request_is_valid() {
    valid().validate().unwrap();
}

#[test]
fn missing_top_level_field() {
    let request = CreateInstanceGroupRequest {
        instance_template: None,
        ..valid()
    };
    assert_eq!(
        missing(&request),
        (
            "yandex.cloud.compute.v1.instancegroup.CreateInstanceGroupRequest",
            "instance_template"
        )
    );
}

#[test]
fn missing_nested_field() {
    let mut request = valid();
    request
        .instance_template
        .as_mut()
        .unwrap()
        .platform_id
        .clear();
    assert_eq!(
        missing(&request),
        (
            "yandex.cloud.compute.v1.instancegroup.InstanceTemplate",
            "platform_id"
        )
    );
}
