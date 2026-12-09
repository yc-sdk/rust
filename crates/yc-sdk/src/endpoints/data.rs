//! Static endpoint data: proto prefix -> endpoint id | `host:port`, and the discovery snapshot.
//! Both slices are sorted by key (binary search).

pub(crate) static MAP: &[(&str, &str)] = &[
    ("yandex.cloud.iam", "iam"),
    ("yandex.cloud.operation", "operation"),
];

pub(crate) static SNAPSHOT: &[(&str, &str)] = &[
    ("iam", "iam.api.cloud.yandex.net:443"),
    ("operation", "operation.api.cloud.yandex.net:443"),
];
