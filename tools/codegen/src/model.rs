//! What the emitter needs to know about services and messages: call kinds, operations, paging,
//! `resolve_id` and the messages that get `Validate` (spec §4).

use std::collections::BTreeSet;

use prost_reflect::{
    DescriptorPool, ExtensionDescriptor, FieldDescriptor, FileDescriptor, Kind, MessageDescriptor,
    MethodDescriptor, ServiceDescriptor, Value,
};

const OPERATION: &str = "yandex.cloud.operation.Operation";

/// The custom options of cloudapi.
pub struct Ext {
    required: ExtensionDescriptor,
    operation: ExtensionDescriptor,
}

impl Ext {
    pub fn from_pool(pool: &DescriptorPool) -> Result<Ext, String> {
        let get = |name: &str| {
            pool.get_extension_by_name(name)
                .ok_or_else(|| format!("extension `{name}` not found"))
        };
        Ok(Ext {
            required: get("yandex.cloud.required")?,
            operation: get("yandex.cloud.api.operation")?,
        })
    }

    /// `(yandex.cloud.required) = true`, ignored inside a real oneof (proto3 `optional` counts).
    pub fn is_required(&self, field: &FieldDescriptor) -> bool {
        let in_oneof = field.containing_oneof().is_some_and(|o| !o.is_synthetic());
        !in_oneof && field.options().get_extension(&self.required).as_bool() == Some(true)
    }

    /// `metadata` and `response` of `(yandex.cloud.api.operation)`, empty strings if absent.
    fn operation(&self, method: &MethodDescriptor) -> Option<(String, String)> {
        let options = method.options();
        if !options.has_extension(&self.operation) {
            return None;
        }
        let Value::Message(annotation) = options.get_extension(&self.operation).into_owned() else {
            return None;
        };
        let text = |name: &str| {
            annotation
                .get_field_by_name(name)
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default()
        };
        Some((text("metadata"), text("response")))
    }
}

/// Type of `Operation.metadata` or `Operation.response`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Payload {
    /// A message, by full proto name.
    Message(String),
    /// Absent or `google.protobuf.Empty`: `()`.
    Unit,
    /// The method has no annotation: raw `prost_types::Any`.
    Any,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallKind {
    Unary,
    Operation {
        metadata: Payload,
        response: Payload,
    },
    ServerStreaming,
    ClientStreaming,
    Bidi,
}

/// A paged method (spec §4.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paging {
    /// The repeated field of the response with the items.
    pub items_field: String,
    /// Full proto name of the item message.
    pub item: String,
}

pub struct MethodModel {
    pub desc: MethodDescriptor,
    pub kind: CallKind,
    pub paging: Option<Paging>,
    pub resolve_id: bool,
}

pub struct ServiceModel {
    pub desc: ServiceDescriptor,
    pub methods: Vec<MethodModel>,
}

/// Models of all services defined in `files`.
pub fn services(
    files: &[FileDescriptor],
    ext: &Ext,
    pool: &DescriptorPool,
) -> Result<Vec<ServiceModel>, String> {
    let mut services = Vec::new();
    for file in files {
        for desc in file.services() {
            let methods = desc
                .methods()
                .map(|m| method(m, ext, pool))
                .collect::<Result<_, String>>()?;
            services.push(ServiceModel { desc, methods });
        }
    }
    Ok(services)
}

fn method(desc: MethodDescriptor, ext: &Ext, pool: &DescriptorPool) -> Result<MethodModel, String> {
    let kind = match (desc.is_client_streaming(), desc.is_server_streaming()) {
        (true, true) => CallKind::Bidi,
        (true, false) => CallKind::ClientStreaming,
        (false, true) => CallKind::ServerStreaming,
        (false, false) if desc.output().full_name() == OPERATION => match ext.operation(&desc) {
            Some((metadata, response)) => CallKind::Operation {
                metadata: payload(&desc, &metadata, pool)?,
                response: payload(&desc, &response, pool)?,
            },
            None => CallKind::Operation {
                metadata: Payload::Any,
                response: Payload::Any,
            },
        },
        (false, false) => CallKind::Unary,
    };
    let paging = if kind == CallKind::Unary {
        paging(&desc.input(), &desc.output())
    } else {
        None
    };
    let resolve_id = paging.is_some() && desc.name() == "List" && {
        let input = desc.input();
        let item = pool
            .get_message_by_name(&paging.as_ref().unwrap().item)
            .expect("item is in the pool");
        let candidate = is_string(input.get_field_by_name("filter"))
            && is_string(item.get_field_by_name("id"))
            && is_string(item.get_field_by_name("name"));
        if candidate && input.get_field_by_name("name").is_some() {
            return Err(format!(
                "{}: request `{}` has a field `name` that clashes with ResolveId::name",
                desc.full_name(),
                input.full_name()
            ));
        }
        candidate
    };
    Ok(MethodModel {
        desc,
        kind,
        paging,
        resolve_id,
    })
}

/// Resolves a type name from an operation annotation by protobuf scope rules, starting from the
/// package of the method's file.
fn payload(
    method: &MethodDescriptor,
    name: &str,
    pool: &DescriptorPool,
) -> Result<Payload, String> {
    if name.is_empty() {
        return Ok(Payload::Unit);
    }
    let mut scope = method.parent_file().package_name().to_string();
    loop {
        let candidate = if name.starts_with('.') || scope.is_empty() {
            name.trim_start_matches('.').to_string()
        } else {
            format!("{scope}.{name}")
        };
        if candidate == "google.protobuf.Empty" {
            return Ok(Payload::Unit);
        }
        if pool.get_message_by_name(&candidate).is_some() {
            return Ok(Payload::Message(candidate));
        }
        if scope.is_empty() || name.starts_with('.') {
            return Err(format!(
                "{}: operation type `{name}` not found",
                method.full_name()
            ));
        }
        scope.truncate(scope.rfind('.').unwrap_or(0));
    }
}

fn paging(input: &MessageDescriptor, output: &MessageDescriptor) -> Option<Paging> {
    let page_size = input.get_field_by_name("page_size")?;
    let integer = matches!(
        page_size.kind(),
        Kind::Int32
            | Kind::Int64
            | Kind::Uint32
            | Kind::Uint64
            | Kind::Sint32
            | Kind::Sint64
            | Kind::Fixed32
            | Kind::Fixed64
            | Kind::Sfixed32
            | Kind::Sfixed64
    );
    if !integer || page_size.is_list() || !is_string(input.get_field_by_name("page_token")) {
        return None;
    }
    if !is_string(output.get_field_by_name("next_page_token")) {
        return None;
    }
    let mut lists = output
        .fields()
        .filter(|f| f.is_list() && matches!(f.kind(), Kind::Message(_)));
    let field = lists.next()?;
    if lists.next().is_some() {
        return None;
    }
    let Kind::Message(item) = field.kind() else {
        unreachable!()
    };
    Some(Paging {
        items_field: field.name().to_string(),
        item: item.full_name().to_string(),
    })
}

fn is_string(field: Option<FieldDescriptor>) -> bool {
    field.is_some_and(|f| f.kind() == Kind::String && !f.is_list() && !f.supports_presence())
}

/// Message type of a field, or of the map value for a map field.
pub fn field_message(field: &FieldDescriptor) -> Option<MessageDescriptor> {
    let kind = if field.is_map() {
        let Kind::Message(entry) = field.kind() else {
            return None;
        };
        entry.map_entry_value_field().kind()
    } else {
        field.kind()
    };
    match kind {
        Kind::Message(m) => Some(m),
        _ => None,
    }
}

/// Full names of messages that get `impl Validate`: those with a required field at any depth.
pub fn validated(pool: &DescriptorPool, ext: &Ext) -> BTreeSet<String> {
    let messages: Vec<MessageDescriptor> = pool
        .all_messages()
        .filter(|m| !m.is_map_entry() && !m.package_name().starts_with("google.protobuf"))
        .collect();
    let mut set: BTreeSet<String> = messages
        .iter()
        .filter(|m| m.fields().any(|f| ext.is_required(&f)))
        .map(|m| m.full_name().to_string())
        .collect();
    loop {
        let before = set.len();
        for m in &messages {
            if !set.contains(m.full_name())
                && m.fields()
                    .any(|f| field_message(&f).is_some_and(|t| set.contains(t.full_name())))
            {
                set.insert(m.full_name().to_string());
            }
        }
        if set.len() == before {
            return set;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    fn service(pool: &DescriptorPool, name: &str) -> ServiceModel {
        let ext = Ext::from_pool(pool).unwrap();
        let desc = pool.get_service_by_name(name).unwrap();
        services(&[desc.parent_file()], &ext, pool)
            .unwrap()
            .into_iter()
            .find(|s| s.desc.full_name() == name)
            .unwrap()
    }

    fn get<'a>(s: &'a ServiceModel, name: &str) -> &'a MethodModel {
        s.methods.iter().find(|m| m.desc.name() == name).unwrap()
    }

    fn msg(name: &str) -> Payload {
        Payload::Message(name.to_string())
    }

    #[test]
    fn call_kinds_and_operations() {
        let pool = testing::pool();
        let s = service(&pool, "yandex.cloud.demo.v1.WidgetService");
        assert_eq!(get(&s, "Get").kind, CallKind::Unary);
        assert_eq!(
            get(&s, "Create").kind,
            CallKind::Operation {
                metadata: msg("yandex.cloud.demo.v1.CreateWidgetMetadata"),
                response: msg("yandex.cloud.demo.v1.Widget")
            }
        );
        assert_eq!(
            get(&s, "Delete").kind,
            CallKind::Operation {
                metadata: msg("yandex.cloud.demo.v1.DeleteWidgetMetadata"),
                response: Payload::Unit
            }
        );
        assert_eq!(
            get(&s, "Touch").kind,
            CallKind::Operation {
                metadata: Payload::Unit,
                response: msg("yandex.cloud.demo.v1.Widget")
            }
        );
        assert_eq!(
            get(&s, "Legacy").kind,
            CallKind::Operation {
                metadata: Payload::Any,
                response: Payload::Any
            }
        );
        assert_eq!(get(&s, "Watch").kind, CallKind::ServerStreaming);
        assert_eq!(get(&s, "Upload").kind, CallKind::ClientStreaming);
        assert_eq!(get(&s, "Chat").kind, CallKind::Bidi);
    }

    #[test]
    fn operation_type_not_found() {
        let pool = testing::pool_with(&[(
            "yandex/cloud/bad/v1/bad.proto",
            r#"syntax = "proto3";
package yandex.cloud.bad.v1;
import "yandex/cloud/api/operation.proto";
import "yandex/cloud/operation/operation.proto";
message R {}
service S {
  rpc Do (R) returns (operation.Operation) {
    option (yandex.cloud.api.operation) = { metadata: "Nope" response: "R" };
  }
}"#,
        )])
        .unwrap();
        let ext = Ext::from_pool(&pool).unwrap();
        let file = pool
            .get_file_by_name("yandex/cloud/bad/v1/bad.proto")
            .unwrap();
        let err = services(&[file], &ext, &pool).err().unwrap();
        assert!(
            err.contains("yandex.cloud.bad.v1.S.Do") && err.contains("`Nope`"),
            "{err}"
        );
    }

    #[test]
    fn paging_and_resolve_id() {
        let pool = testing::pool();
        let s = service(&pool, "yandex.cloud.demo.v1.WidgetService");
        let list = get(&s, "List");
        assert_eq!(
            list.paging,
            Some(Paging {
                items_field: "widgets".into(),
                item: "yandex.cloud.demo.v1.Widget".into()
            })
        );
        assert!(list.resolve_id);
        assert!(get(&s, "Get").paging.is_none());

        let s = service(&pool, "yandex.cloud.demo.v1.PagingCasesService");
        for name in [
            "TwoLists",
            "NoToken",
            "MapOnly",
            "ListStream",
            "ListOperations",
        ] {
            assert!(get(&s, name).paging.is_none(), "{name}");
        }
        // Paged, but no `filter` / not named `List`.
        for name in ["List", "Find"] {
            assert!(
                get(&s, name).paging.is_some() && !get(&s, name).resolve_id,
                "{name}"
            );
        }
        // Items without `name`.
        let s = service(&pool, "yandex.cloud.demo.v1.sub.ThingService");
        assert!(get(&s, "List").paging.is_some() && !get(&s, "List").resolve_id);
    }

    #[test]
    fn optional_string_is_not_a_paging_token() {
        let pool = testing::pool_with(&[(
            "yandex/cloud/kinds/v1/kinds.proto",
            "syntax = \"proto3\";\npackage yandex.cloud.kinds.v1;\n\
             service S { rpc List (Req) returns (Res); }\n\
             message Item { string id = 1; string name = 2; }\n\
             message Req { int64 page_size = 1; optional string page_token = 2; }\n\
             message Res { repeated Item items = 1; string next_page_token = 2; }\n",
        )])
        .unwrap();
        let s = service(&pool, "yandex.cloud.kinds.v1.S");
        assert!(get(&s, "List").paging.is_none());
    }

    #[test]
    fn resolve_id_name_clash_is_an_error() {
        let pool = testing::pool_with(&[(
            "yandex/cloud/bad/v1/bad.proto",
            r#"syntax = "proto3";
package yandex.cloud.bad.v1;
message Item { string id = 1; string name = 2; }
message Req { int64 page_size = 1; string page_token = 2; string filter = 3; string name = 4; }
message Res { repeated Item items = 1; string next_page_token = 2; }
service S { rpc List (Req) returns (Res); }"#,
        )])
        .unwrap();
        let ext = Ext::from_pool(&pool).unwrap();
        let file = pool
            .get_file_by_name("yandex/cloud/bad/v1/bad.proto")
            .unwrap();
        let err = services(&[file], &ext, &pool).err().unwrap();
        assert!(
            err.contains("yandex.cloud.bad.v1.S.List") && err.contains("`name`"),
            "{err}"
        );
    }

    #[test]
    fn validated_messages() {
        let pool = testing::pool();
        let set = validated(&pool, &Ext::from_pool(&pool).unwrap());
        let demo = |n: &str| format!("yandex.cloud.demo.v1.{n}");
        for name in [
            "GetWidgetRequest",
            "CreateWidgetRequest",
            "Spec",
            "Widget.Part",
            "Widget",
            "ListWidgetsResponse",
            "Node",
            "Leaf",
        ] {
            assert!(set.contains(&demo(name)), "{name}");
        }
        for name in ["Chunk", "CreateWidgetMetadata", "Loop", "PageRequest"] {
            assert!(!set.contains(&demo(name)), "{name}");
        }
        assert!(set.contains("yandex.cloud.operation.GetOperationRequest"));
        assert!(!set.contains("yandex.cloud.iam.v1.CreateIamTokenRequest"));
    }

    #[test]
    fn required_in_oneof_is_ignored() {
        let pool = testing::pool();
        let ext = Ext::from_pool(&pool).unwrap();
        let m = pool
            .get_message_by_name("yandex.cloud.demo.v1.CreateWidgetRequest")
            .unwrap();
        assert!(!ext.is_required(&m.get_field_by_name("image_id").unwrap()));
        assert!(ext.is_required(&m.get_field_by_name("folder_id").unwrap()));
    }
}
