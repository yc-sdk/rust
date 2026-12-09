# yc-sdk-datasphere

Yandex Cloud SDK for Rust: messages and clients of the `datasphere` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-datasphere
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_datasphere::v1` | `v1` | `AppTokenClient`, `FolderBudgetClient`, `NodeClient`, `ProjectDataClient`, `ProjectClient` |
| `yc_sdk_datasphere::v2` | `v2` | `CommunityClient`, `DatasetClient`, `DockerImageClient`, `DockerImageV2Client`, `ProjectClient`, `S3Client` |
| `yc_sdk_datasphere::v2::jobs` | `v2-jobs` | `ProjectJobClient` |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
