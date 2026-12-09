# yc-sdk-mdb

Yandex Cloud SDK for Rust: messages and clients of the `mdb` API, generated from
[cloudapi](https://github.com/yandex-cloud/cloudapi).

```sh
cargo add yc-sdk yc-sdk-mdb
```

## Modules

Every feature is on by default; turn them off with `default-features = false` and enable only
the modules you need.

| Module | Feature | Clients |
| --- | --- | --- |
| `yc_sdk_mdb::clickhouse::v1` | `clickhouse-v1` | `BackupClient`, `ChangeFreezeClient`, `ClusterExtensionClient`, `ClusterClient`, `DatabaseClient`, `ExtensionClient`, `FormatSchemaClient`, `MaintenanceClient`, `MlModelClient`, `ResourcePresetClient`, `UserClient`, `VersionsClient` |
| `yc_sdk_mdb::clickhouse::v1::config` | `clickhouse-v1-config` |  |
| `yc_sdk_mdb::elasticsearch::v1` | `elasticsearch-v1` | `AuthClient`, `BackupClient`, `ClusterClient`, `ExtensionClient`, `ResourcePresetClient`, `UserClient` |
| `yc_sdk_mdb::elasticsearch::v1::config` | `elasticsearch-v1-config` |  |
| `yc_sdk_mdb::greenplum::v1` | `greenplum-v1` | `BackupClient`, `ChangeFreezeClient`, `ClusterClient`, `HbaRuleClient`, `MaintenanceClient`, `PxfDatasourceClient`, `ResourceGroupClient`, `ResourcePresetClient`, `UserClient`, `VersionsClient` |
| `yc_sdk_mdb::kafka::v1` | `kafka-v1` | `ChangeFreezeClient`, `ClusterClient`, `ConnectorClient`, `MaintenanceClient`, `ResourcePresetClient`, `TopicClient`, `UserClient`, `VersionsClient` |
| `yc_sdk_mdb::mongodb::v1` | `mongodb-v1` | `BackupRetentionPolicyClient`, `BackupClient`, `ChangeFreezeClient`, `ClusterClient`, `DatabaseClient`, `MaintenanceClient`, `ResourcePresetClient`, `UserClient`, `VersionsClient` |
| `yc_sdk_mdb::mongodb::v1::config` | `mongodb-v1-config` |  |
| `yc_sdk_mdb::mysql::v1` | `mysql-v1` | `BackupRetentionPolicyClient`, `BackupClient`, `ChangeFreezeClient`, `ClusterClient`, `DatabaseClient`, `MaintenanceClient`, `ResourcePresetClient`, `UserClient`, `VersionsClient` |
| `yc_sdk_mdb::mysql::v1::config` | `mysql-v1-config` |  |
| `yc_sdk_mdb::mysql::v1alpha` | `mysql-v1alpha` | `BackupClient`, `ClusterClient`, `DatabaseClient`, `ResourcePresetClient`, `UserClient` |
| `yc_sdk_mdb::mysql::v1alpha::config` | `mysql-v1alpha-config` |  |
| `yc_sdk_mdb::opensearch::v1` | `opensearch-v1` | `BackupRetentionPolicyClient`, `BackupClient`, `ChangeFreezeClient`, `ClusterClient`, `ExtensionClient`, `MaintenanceClient`, `ResourcePresetClient`, `UserClient`, `VersionsClient` |
| `yc_sdk_mdb::opensearch::v1::config` | `opensearch-v1-config` |  |
| `yc_sdk_mdb::opensearch::v1::extension` | `opensearch-v1-extension` |  |
| `yc_sdk_mdb::operationlog::v1` | `operationlog-v1` |  |
| `yc_sdk_mdb::postgresql::v1` | `postgresql-v1` | `BackupRetentionPolicyClient`, `BackupClient`, `ChangeFreezeClient`, `ClusterClient`, `DatabaseClient`, `MaintenanceClient`, `ManagedRepackClient`, `PerformanceDiagnosticsClient`, `ResourcePresetClient`, `UserClient`, `VersionsClient` |
| `yc_sdk_mdb::postgresql::v1::config` | `postgresql-v1-config` |  |
| `yc_sdk_mdb::redis::v1` | `redis-v1` | `BackupRetentionPolicyClient`, `BackupClient`, `ChangeFreezeClient`, `ClusterClient`, `MaintenanceClient`, `ResourcePresetClient`, `UserClient`, `VersionsClient` |
| `yc_sdk_mdb::redis::v1::config` | `redis-v1-config` |  |
| `yc_sdk_mdb::spqr::v1` | `spqr-v1` | `BackupClient`, `ChangeFreezeClient`, `ClusterClient`, `DatabaseClient`, `MaintenanceClient`, `ResourcePresetClient`, `UserClient` |
| `yc_sdk_mdb::sqlserver::v1` | `sqlserver-v1` | `BackupClient`, `ClusterClient`, `DatabaseClient`, `ResourcePresetClient`, `UserClient` |
| `yc_sdk_mdb::sqlserver::v1::config` | `sqlserver-v1-config` |  |
| `yc_sdk_mdb::v1` | `v1` |  |
| `yc_sdk_mdb::zonalshift::v1` | `zonalshift-v1` | `ZonalShiftClient` |

See the [SDK README](https://github.com/yc-sdk/rust#readme) for setup and usage.

## License

MIT, see `LICENSE`. The API definitions come from cloudapi, see `NOTICE`.
