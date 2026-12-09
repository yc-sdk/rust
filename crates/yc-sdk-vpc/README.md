# yc-sdk-vpc

Yandex Cloud SDK for Rust: messages and clients of the `vpc` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-vpc
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_vpc::v1` | `v1` | `AddressClient`, `GatewayClient`, `NetworkClient`, `RouteTableClient`, `SecurityGroupClient`, `SubnetClient` |
| `yc_sdk_vpc::v1::privatelink` | `v1-privatelink` | `PrivateEndpointClient` |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
