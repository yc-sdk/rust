# yc-sdk-serverless

Yandex Cloud SDK for Rust: messages and clients of the `serverless` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-serverless
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_serverless::apigateway::v1` | `apigateway-v1` | `ApiGatewayClient` |
| `yc_sdk_serverless::apigateway::websocket::v1` | `apigateway-websocket-v1` | `ConnectionClient` |
| `yc_sdk_serverless::containers::v1` | `containers-v1` | `ContainerClient` |
| `yc_sdk_serverless::eventrouter::v1` | `eventrouter-v1` | `BusClient`, `ConnectorClient`, `EventClient`, `RuleClient` |
| `yc_sdk_serverless::functions::v1` | `functions-v1` | `FunctionClient`, `NetworkClient` |
| `yc_sdk_serverless::mcpgateway::v1` | `mcpgateway-v1` | `McpGatewayClient` |
| `yc_sdk_serverless::mdbproxy::v1` | `mdbproxy-v1` | `ProxyClient` |
| `yc_sdk_serverless::triggers::v1` | `triggers-v1` | `TriggerClient` |
| `yc_sdk_serverless::triggers::v2` | `triggers-v2` | `TriggerClient` |
| `yc_sdk_serverless::workflows::v1` | `workflows-v1` | `ExecutionClient`, `WorkflowClient` |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
