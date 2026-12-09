# yc-sdk-iam

Yandex Cloud SDK for Rust: messages and clients of the `iam` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-iam
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_iam` | — |  |
| `yc_sdk_iam::v1` | `v1` | `AccessAnalyzerClient`, `AccessPolicyTemplateClient`, `ApiKeyClient`, `KeyClient`, `OAuthClientSecretClient`, `OAuthClientClient`, `RefreshTokenClient`, `RoleClient`, `ServiceAccountClient`, `ServiceControlClient`, `SubjectDetailsClient`, `UserAccountClient`, `YandexPassportUserAccountClient`, `IamTokenClient` |
| `yc_sdk_iam::v1::awscompatibility` | `v1-awscompatibility` | `AccessKeyClient`, `TemporaryAccessKeyClient` |
| `yc_sdk_iam::v1::workload` | `v1-workload` | `FederatedCredentialClient` |
| `yc_sdk_iam::v1::workload::oidc` | `v1-workload-oidc` | `FederationClient` |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
