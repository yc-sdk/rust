# yc-sdk-kms

Yandex Cloud SDK for Rust: messages and clients of the `kms` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-kms
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_kms::v1` | `v1` | `SymmetricCryptoClient`, `SymmetricKeyClient` |
| `yc_sdk_kms::v1::asymmetricencryption` | `v1-asymmetricencryption` | `AsymmetricEncryptionCryptoClient`, `AsymmetricEncryptionKeyClient` |
| `yc_sdk_kms::v1::asymmetricsignature` | `v1-asymmetricsignature` | `AsymmetricSignatureCryptoClient`, `AsymmetricSignatureKeyClient` |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
