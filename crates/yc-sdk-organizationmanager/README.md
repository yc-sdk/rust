# yc-sdk-organizationmanager

Yandex Cloud SDK for Rust: messages and clients of the `organizationmanager` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-organizationmanager
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_organizationmanager::v1` | `v1` | `GroupMappingClient`, `GroupClient`, `MfaEnforcementClient`, `OrganizationClient`, `OsLoginClient`, `SshCertificateClient`, `UserClient`, `UserSshKeyClient` |
| `yc_sdk_organizationmanager::v1::idp` | `v1-idp` | `PasswordAuthClient`, `SynchronizationClient`, `SynchronizationSessionClient`, `UserClient`, `UserpoolClient` |
| `yc_sdk_organizationmanager::v1::idp::application::linked` | `v1-idp-application-linked` | `ApplicationClient` |
| `yc_sdk_organizationmanager::v1::idp::application::oauth` | `v1-idp-application-oauth` | `ApplicationClient` |
| `yc_sdk_organizationmanager::v1::idp::application::radius` | `v1-idp-application-radius` | `ApplicationClient` |
| `yc_sdk_organizationmanager::v1::idp::application::saml` | `v1-idp-application-saml` | `ApplicationClient`, `SignatureCertificateClient` |
| `yc_sdk_organizationmanager::v1::policy` | `v1-policy` | `AuthenticationPolicyRuleClient` |
| `yc_sdk_organizationmanager::v1::saml` | `v1-saml` | `CertificateClient`, `FederationClient` |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
