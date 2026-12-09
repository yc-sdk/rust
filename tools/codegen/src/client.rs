//! Clients and their builders (spec §4.1–4.6).
//!
//! Client modules may contain builders named like prelude items (`Send`, `Clone`, `Copy` are real
//! RPC names), so the emitted code spells every std item with its full path.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use prost_reflect::{FieldDescriptor, FileDescriptor, Kind, MessageDescriptor};

use crate::layout::Loc;
use crate::model::{CallKind, MethodModel, Payload, ServiceModel};
use crate::names::{client_name, setter_name, to_snake, to_upper_camel};
use crate::types::TypeIndex;

const STRING: &str = "::std::string::String";
const INTO_STRING: &str = "impl ::core::convert::Into<::std::string::String>";
const SOME: &str = "::core::option::Option::Some";
const DEFAULT: &str = "::core::default::Default::default()";
const CLIENT: &str = "::yc_sdk::__private::Client";
const OPTIONS: &str = "::yc_sdk::__private::CallOptions";
const VALIDATE: &str = "::yc_sdk::__private::Validate";
const PAGING_FIELDS: &[&str] = &["filter", "page_token", "page_size"];
const EMPTY: &str = "google.protobuf.Empty";

/// `///` doc lines for the descriptor at `path` in `file`, from the proto comments.
pub fn doc(file: &FileDescriptor, path: &[i32]) -> String {
    let Some(info) = &file.file_descriptor_proto().source_code_info else {
        return String::new();
    };
    let Some(location) = info.location.iter().find(|l| l.path == path) else {
        return String::new();
    };
    let lines = |c: &Option<String>| {
        c.as_deref()
            .map_or(Vec::new(), |c| c.lines().map(str::to_string).collect())
    };
    let comments = prost_build::Comments {
        leading_detached: Vec::new(),
        leading: lines(&location.leading_comments),
        trailing: lines(&location.trailing_comments),
    };
    let mut out = String::new();
    comments.append_with_indent(0, &mut out);
    out
}

/// Where the client module lives and which messages have `Validate`.
pub struct Ctx<'a> {
    pub loc: &'a Loc,
    pub index: &'a TypeIndex,
    pub validated: &'a BTreeSet<String>,
}

impl Ctx<'_> {
    /// Path of a type from the client module (one level below the group module).
    fn ty(&self, full: &str) -> Result<String, String> {
        self.index.path(full, self.loc, 1)
    }

    fn validate_call(&self, request: &MessageDescriptor, target: &str) -> Result<String, String> {
        if !self.validated.contains(request.full_name()) {
            return Ok(String::new());
        }
        Ok(format!(
            "<{} as {VALIDATE}>::validate({target})?;\n",
            self.ty(request.full_name())?
        ))
    }
}

/// Code of the client module for `service`.
pub fn emit(service: &ServiceModel, ctx: &Ctx) -> Result<String, String> {
    let desc = &service.desc;
    let client = client_name(desc.name());
    let mut out = String::new();
    out += &doc(&desc.parent_file(), desc.path());
    writeln!(
        out,
        "#[derive(Clone, Debug)]\npub struct {client} {{\n    inner: {CLIENT},\n}}\n"
    )
    .unwrap();
    writeln!(out, "impl {client} {{").unwrap();
    writeln!(out, "/// Creates a client of `{}`.", desc.full_name()).unwrap();
    writeln!(
        out,
        "pub fn new(sdk: &::yc_sdk::Sdk) -> ::yc_sdk::Result<Self> {{\n{CLIENT}::new(sdk, \"{}\").map(|inner| Self {{ inner }})\n}}",
        desc.full_name()
    )
    .unwrap();
    for m in &service.methods {
        out += &doc(&m.desc.parent_file(), m.desc.path());
        let builder = to_upper_camel(m.desc.name());
        let body = if is_streaming_input(&m.kind) {
            "requests: ::core::option::Option::None, "
        } else if m.desc.input().full_name() == EMPTY {
            ""
        } else {
            "request: ::core::default::Default::default(), "
        };
        writeln!(
            out,
            "pub fn {}(&self) -> {builder} {{\n{builder} {{ client: self.inner.clone(), {body}options: {DEFAULT} }}\n}}",
            to_snake(m.desc.name())
        )
        .unwrap();
        if m.resolve_id {
            writeln!(
                out,
                "/// Resolves the ID of a resource by its name with [`{client}::{}`].\npub fn resolve_id(&self) -> ResolveId {{\nResolveId {{ client: self.inner.clone(), request: {DEFAULT}, name: {STRING}::new(), options: {DEFAULT} }}\n}}",
                to_snake(m.desc.name())
            )
            .unwrap();
        }
    }
    out += "}\n";
    for m in &service.methods {
        out += &builder(&client, desc.full_name(), m, ctx)?;
    }
    Ok(out)
}

fn is_streaming_input(kind: &CallKind) -> bool {
    matches!(kind, CallKind::ClientStreaming | CallKind::Bidi)
}

fn builder(client: &str, service: &str, m: &MethodModel, ctx: &Ctx) -> Result<String, String> {
    let name = to_upper_camel(m.desc.name());
    let method = to_snake(m.desc.name());
    let path = format!("/{service}/{}", m.desc.name());
    let input = m.desc.input();
    let req = ctx.ty(input.full_name())?;
    let res = ctx.ty(m.desc.output().full_name())?;
    let mut out = String::new();
    writeln!(out, "/// Builder for [`{client}::{method}`].\n#[must_use]\npub struct {name} {{\nclient: {CLIENT},").unwrap();
    // `google.protobuf.Empty` is `()`: no field, the call gets a literal `()` (`clippy::unit_arg`).
    let empty_input = input.full_name() == EMPTY;
    let request = if empty_input { "()" } else { "self.request" };
    if is_streaming_input(&m.kind) {
        writeln!(
            out,
            "requests: ::core::option::Option<::yc_sdk::__private::RequestStream<{req}>>,"
        )
        .unwrap();
    } else if !empty_input {
        writeln!(out, "request: {req},").unwrap();
    }
    writeln!(out, "options: {OPTIONS},\n}}\n\nimpl {name} {{").unwrap();
    if is_streaming_input(&m.kind) {
        writeln!(
            out,
            "/// Sets the stream of requests; without it an empty stream is sent.\npub fn requests(mut self, requests: impl ::yc_sdk::Stream<Item = {req}> + ::core::marker::Send + 'static) -> Self {{\nself.requests = {SOME}(::std::boxed::Box::pin(requests));\nself\n}}"
        )
        .unwrap();
    } else {
        out += &setters(&input, ctx, &[])?;
    }
    out += &per_call(matches!(
        m.kind,
        CallKind::Unary | CallKind::Operation { .. }
    ));
    let validate = ctx.validate_call(&input, "&self.request")?;
    match &m.kind {
        CallKind::Unary => writeln!(
            out,
            "/// Sends the request.\npub async fn send(self) -> ::yc_sdk::Result<{res}> {{\n{validate}self.client.unary(\"{path}\", {request}, self.options).await\n}}"
        ),
        CallKind::Operation { metadata, response } => {
            let (mt, mu) = payload(metadata, ctx)?;
            let (rt, ru) = payload(response, ctx)?;
            writeln!(
                out,
                "/// Sends the request; the result is a long-running operation.\npub async fn send(self) -> ::yc_sdk::Result<::yc_sdk::Operation<{mt}, {rt}>> {{\n{validate}self.client.operation(\"{path}\", {request}, self.options, {mu}, {ru}).await\n}}"
            )
        }
        CallKind::ServerStreaming => writeln!(
            out,
            "/// Sends the request; the responses arrive as a stream.\npub async fn send(self) -> ::yc_sdk::Result<::yc_sdk::BoxStream<{res}>> {{\n{validate}self.client.server_streaming(\"{path}\", {request}, self.options).await\n}}"
        ),
        CallKind::ClientStreaming => writeln!(
            out,
            "/// Sends the stream of requests.\npub async fn send(self) -> ::yc_sdk::Result<{res}> {{\nself.client.client_streaming(\"{path}\", self.requests, self.options).await\n}}"
        ),
        CallKind::Bidi => writeln!(
            out,
            "/// Sends the stream of requests; the responses arrive as a stream.\npub async fn send(self) -> ::yc_sdk::Result<::yc_sdk::BoxStream<{res}>> {{\nself.client.bidi_streaming(\"{path}\", self.requests, self.options).await\n}}"
        ),
    }
    .unwrap();
    if let Some(paging) = &m.paging {
        let item = ctx.ty(&paging.item)?;
        let paging_fn = paging_fn_name(&method);
        writeln!(
            out,
            "/// Returns the items of all pages as a stream; required fields are checked on the first poll.\npub fn items(self) -> ::yc_sdk::BoxStream<{item}> {{\nself.client.items(\"{path}\", self.request, self.options, {paging_fn}())\n}}\n/// Returns all pages as a stream; required fields are checked on the first poll.\npub fn pages(self) -> ::yc_sdk::BoxStream<{res}> {{\nself.client.pages(\"{path}\", self.request, self.options, {paging_fn}())\n}}"
        )
        .unwrap();
    }
    out += "}\n";
    if let Some(paging) = &m.paging {
        let item = ctx.ty(&paging.item)?;
        let validate = if ctx.validated.contains(input.full_name()) {
            format!("{SOME}(<{req} as {VALIDATE}>::validate)")
        } else {
            "::core::option::Option::None".to_string()
        };
        writeln!(
            out,
            "fn {}() -> ::yc_sdk::__private::Paging<{req}, {res}, {item}> {{\nfn set_page_token(request: &mut {req}, token: {STRING}) {{\nrequest.page_token = token;\n}}\nfn split(response: {res}) -> ({STRING}, ::std::vec::Vec<{item}>) {{\n(response.next_page_token, response.{})\n}}\n::yc_sdk::__private::Paging {{ set_page_token, split, validate: {validate} }}\n}}",
            paging_fn_name(&method),
            to_snake(&paging.items_field)
        )
        .unwrap();
    }
    if m.resolve_id {
        out += &resolve_id(client, &method, &path, m, ctx)?;
    }
    Ok(out)
}

fn paging_fn_name(method: &str) -> String {
    format!("{}_paging", method.trim_start_matches("r#"))
}

fn resolve_id(
    client: &str,
    method: &str,
    path: &str,
    m: &MethodModel,
    ctx: &Ctx,
) -> Result<String, String> {
    let input = m.desc.input();
    let paging = m.paging.as_ref().expect("resolve_id implies paging");
    let req = ctx.ty(input.full_name())?;
    let item = ctx.ty(&paging.item)?;
    let mut out = String::new();
    writeln!(
        out,
        "/// Builder for [`{client}::resolve_id`].\n#[must_use]\npub struct ResolveId {{\nclient: {CLIENT},\nrequest: {req},\nname: {STRING},\noptions: {OPTIONS},\n}}\n\nimpl ResolveId {{\n/// Name of the resource.\npub fn name(mut self, name: {INTO_STRING}) -> Self {{\nself.name = name.into();\nself\n}}"
    )
    .unwrap();
    out += &setters(&input, ctx, PAGING_FIELDS)?;
    out += &per_call(false);
    writeln!(
        out,
        "/// Lists the resources filtered by name and returns the ID of the one found.\npub async fn send(self) -> ::yc_sdk::Result<{STRING}> {{\nfn set_filter(request: &mut {req}, filter: {STRING}) {{\nrequest.filter = filter;\n}}\nfn id_name(item: &{item}) -> (&str, &str) {{\n(&item.id, &item.name)\n}}\nif self.name.is_empty() {{\nreturn ::core::result::Result::Err(::yc_sdk::__private::missing_field(\"{}\", \"name\"));\n}}\nself.client.resolve_id(\"{path}\", self.request, self.name, self.options, {}(), set_filter, id_name).await\n}}\n}}",
        input.full_name(),
        paging_fn_name(method)
    )
    .unwrap();
    Ok(out)
}

/// `timeout` and `header` for every builder, `idempotency_key` for unary ones.
fn per_call(idempotency_key: bool) -> String {
    let mut out = format!(
        "/// Sets the timeout of the call.\npub fn timeout(mut self, timeout: ::core::time::Duration) -> Self {{\nself.options.timeout = {SOME}(timeout);\nself\n}}\n/// Adds a header to the call.\npub fn header(mut self, name: {INTO_STRING}, value: {INTO_STRING}) -> Self {{\nself.options.headers.push((name.into(), value.into()));\nself\n}}\n"
    );
    if idempotency_key {
        write!(
            out,
            "/// Sets the idempotency key of the call.\npub fn idempotency_key(mut self, key: {INTO_STRING}) -> Self {{\nself.options.idempotency_key = {SOME}(key.into());\nself\n}}\n"
        )
        .unwrap();
    }
    out
}

/// Type of the operation payload and its unpacker.
fn payload(p: &Payload, ctx: &Ctx) -> Result<(String, String), String> {
    Ok(match p {
        Payload::Message(name) => {
            let ty = ctx.ty(name)?;
            let unpack = format!("::yc_sdk::__private::unpack::<{ty}>");
            (ty, unpack)
        }
        Payload::Unit => (
            "()".to_string(),
            "::yc_sdk::__private::unpack_unit".to_string(),
        ),
        Payload::Any => (
            "::prost_types::Any".to_string(),
            "::yc_sdk::__private::unpack_raw".to_string(),
        ),
    })
}

/// Setters for the fields of `request` (oneof members via one setter per oneof), except `skip`.
fn setters(request: &MessageDescriptor, ctx: &Ctx, skip: &[&str]) -> Result<String, String> {
    let mut out = String::new();
    for field in request.fields() {
        if skip.contains(&field.name())
            || field.containing_oneof().is_some_and(|o| !o.is_synthetic())
        {
            continue;
        }
        let (param, value) = setter_value(&field, ctx)?;
        out += &doc(&field.parent_file(), field.path());
        if field
            .field_descriptor_proto()
            .options
            .as_ref()
            .is_some_and(|o| o.deprecated())
        {
            out += "#[deprecated]\n";
        }
        writeln!(
            out,
            "pub fn {}(mut self, value: {param}) -> Self {{\nself.request.{} = {value};\nself\n}}",
            setter_name(field.name()),
            to_snake(field.name())
        )
        .unwrap();
    }
    for oneof in request.oneofs().filter(|o| !o.is_synthetic()) {
        let ty = format!(
            "{}::{}",
            ctx.index.scope(request.full_name(), ctx.loc, 1)?,
            to_upper_camel(oneof.name())
        );
        out += &doc(&oneof.parent_file(), oneof.path());
        writeln!(
            out,
            "pub fn {}(mut self, value: {ty}) -> Self {{\nself.request.{} = {SOME}(value);\nself\n}}",
            setter_name(oneof.name()),
            to_snake(oneof.name())
        )
        .unwrap();
    }
    Ok(out)
}

/// Parameter type of a setter and the expression stored from `value` (table in spec §4.2).
fn setter_value(field: &FieldDescriptor, ctx: &Ctx) -> Result<(String, String), String> {
    if field.is_map() {
        let Kind::Message(entry) = field.kind() else {
            unreachable!("map field is a message")
        };
        let key = stored_type(&entry.map_entry_key_field().kind(), ctx)?;
        let value = stored_type(&entry.map_entry_value_field().kind(), ctx)?;
        return Ok((
            format!("::std::collections::HashMap<{key}, {value}>"),
            "value".to_string(),
        ));
    }
    let kind = field.kind();
    let (param, convert) = element(&kind, ctx)?;
    if field.is_list() {
        let collect = match convert {
            Convert::Same => "value.into_iter().collect()",
            Convert::Into => "value.into_iter().map(::core::convert::Into::into).collect()",
            Convert::Enum => "value.into_iter().map(|v| v as i32).collect()",
        };
        return Ok((
            format!("impl ::core::iter::IntoIterator<Item = {param}>"),
            collect.to_string(),
        ));
    }
    let value = match convert {
        Convert::Same => "value",
        Convert::Into => "value.into()",
        Convert::Enum => "value as i32",
    };
    let value = if field.supports_presence() {
        format!("{SOME}({value})")
    } else {
        value.to_string()
    };
    Ok((param, value))
}

enum Convert {
    Same,
    Into,
    Enum,
}

/// Setter parameter type of a single value and how it converts to the stored type.
fn element(kind: &Kind, ctx: &Ctx) -> Result<(String, Convert), String> {
    Ok(match kind {
        Kind::String => (INTO_STRING.to_string(), Convert::Into),
        Kind::Bytes => (
            "impl ::core::convert::Into<::std::vec::Vec<u8>>".to_string(),
            Convert::Into,
        ),
        Kind::Enum(e) => (ctx.ty(e.full_name())?, Convert::Enum),
        Kind::Message(m) => (ctx.ty(m.full_name())?, Convert::Same),
        scalar => (scalar_type(scalar).to_string(), Convert::Same),
    })
}

/// The type prost stores for a map key or value.
fn stored_type(kind: &Kind, ctx: &Ctx) -> Result<String, String> {
    Ok(match kind {
        Kind::String => STRING.to_string(),
        Kind::Bytes => "::std::vec::Vec<u8>".to_string(),
        Kind::Enum(_) => "i32".to_string(),
        Kind::Message(m) => ctx.ty(m.full_name())?,
        scalar => scalar_type(scalar).to_string(),
    })
}

fn scalar_type(kind: &Kind) -> &'static str {
    match kind {
        Kind::Double => "f64",
        Kind::Float => "f32",
        Kind::Int32 | Kind::Sint32 | Kind::Sfixed32 => "i32",
        Kind::Int64 | Kind::Sint64 | Kind::Sfixed64 => "i64",
        Kind::Uint32 | Kind::Fixed32 => "u32",
        Kind::Uint64 | Kind::Fixed64 => "u64",
        Kind::Bool => "bool",
        other => unreachable!("not a scalar: {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{layout, model, testing};

    fn emitted(service: &str) -> String {
        let pool = testing::pool();
        let index = TypeIndex::new(&testing::groups(&pool));
        let ext = model::Ext::from_pool(&pool).unwrap();
        let validated = model::validated(&pool, &ext);
        let file = pool.get_service_by_name(service).unwrap().parent_file();
        let loc = layout::place(file.name(), true).unwrap().unwrap();
        let services = model::services(&[file], &ext, &pool).unwrap();
        let s = services
            .iter()
            .find(|s| s.desc.full_name() == service)
            .unwrap();
        emit(
            s,
            &Ctx {
                loc: &loc,
                index: &index,
                validated: &validated,
            },
        )
        .unwrap()
    }

    /// The text of one builder: from its struct to the next builder.
    fn section<'a>(code: &'a str, builder: &str) -> &'a str {
        let start = code
            .find(&format!("pub struct {builder} {{"))
            .unwrap_or_else(|| panic!("no {builder}"));
        let rest = &code[start..];
        let end = rest[1..]
            .find("/// Builder for")
            .map_or(rest.len(), |i| i + 1);
        &rest[..end]
    }

    #[test]
    fn client_struct_and_methods() {
        let code = emitted("yandex.cloud.demo.v1.WidgetService");
        assert!(code.starts_with("/// Manages widgets.\n#[derive(Clone, Debug)]\npub struct WidgetClient {\n    inner: ::yc_sdk::__private::Client,\n}"), "{code}");
        assert!(code.contains("::yc_sdk::__private::Client::new(sdk, \"yandex.cloud.demo.v1.WidgetService\").map(|inner| Self { inner })"));
        assert!(code.contains("/// Returns the widget.\npub fn get(&self) -> Get {\nGet { client: self.inner.clone(), request: ::core::default::Default::default(), options: ::core::default::Default::default() }"));
        assert!(code.contains("pub fn upload(&self) -> Upload {\nUpload { client: self.inner.clone(), requests: ::core::option::Option::None, options:"));
        assert!(code.contains("pub fn resolve_id(&self) -> ResolveId {"));
        let code = emitted("speechkit.stt.v3.Recognizer");
        assert!(
            code.contains("pub struct RecognizerClient {")
                && code.contains("\"speechkit.stt.v3.Recognizer\"")
        );
    }

    #[test]
    fn setters_follow_the_table() {
        let code = emitted("yandex.cloud.demo.v1.WidgetService");
        let create = section(&code, "Create");
        for expected in [
            "pub fn folder_id(mut self, value: impl ::core::convert::Into<::std::string::String>) -> Self {\nself.request.folder_id = value.into();",
            "pub fn r#type(mut self, value: impl ::core::convert::Into<::std::string::String>) -> Self {\nself.request.r#type = value.into();",
            "pub fn color(mut self, value: super::widget::Color) -> Self {\nself.request.color = value as i32;",
            "pub fn zone_ids(mut self, value: impl ::core::iter::IntoIterator<Item = impl ::core::convert::Into<::std::string::String>>) -> Self {\nself.request.zone_ids = value.into_iter().map(::core::convert::Into::into).collect();",
            "pub fn parts(mut self, value: impl ::core::iter::IntoIterator<Item = super::widget::Part>) -> Self {\nself.request.parts = value.into_iter().collect();",
            "pub fn colors(mut self, value: impl ::core::iter::IntoIterator<Item = super::widget::Color>) -> Self {\nself.request.colors = value.into_iter().map(|v| v as i32).collect();",
            "pub fn labels(mut self, value: ::std::collections::HashMap<::std::string::String, ::std::string::String>) -> Self {\nself.request.labels = value;",
            "pub fn spec(mut self, value: super::Spec) -> Self {\nself.request.spec = ::core::option::Option::Some(value);",
            "pub fn description(mut self, value: impl ::core::convert::Into<::std::string::String>) -> Self {\nself.request.description = ::core::option::Option::Some(value.into());",
            "pub fn payload(mut self, value: impl ::core::convert::Into<::std::vec::Vec<u8>>) -> Self {\nself.request.payload = value.into();",
            "pub fn size(mut self, value: i64) -> Self {\nself.request.size = ::core::option::Option::Some(value);",
            "pub fn enabled(mut self, value: bool) -> Self {\nself.request.enabled = value;",
            "pub fn idempotency_key_field(mut self, value: impl ::core::convert::Into<::std::string::String>) -> Self {\nself.request.idempotency_key = value.into();",
            "pub fn source(mut self, value: super::create_widget_request::Source) -> Self {\nself.request.source = ::core::option::Option::Some(value);",
        ] {
            assert!(
                create.contains(expected),
                "missing:\n{expected}\nin:\n{create}"
            );
        }
        assert!(
            !create.contains("pub fn image_id("),
            "oneof members have no own setters"
        );
        assert!(section(&code, "Get").contains("/// ID of the widget.\npub fn widget_id("));
    }

    #[test]
    fn per_call_methods() {
        let code = emitted("yandex.cloud.demo.v1.WidgetService");
        for builder in ["Get", "Create", "Ping"] {
            assert!(
                section(&code, builder).contains("pub fn idempotency_key(mut self, key:"),
                "{builder}"
            );
        }
        for builder in ["Watch", "Upload", "Chat", "ResolveId"] {
            assert!(
                !section(&code, builder).contains("pub fn idempotency_key("),
                "{builder}"
            );
        }
        for builder in ["Get", "Watch", "Upload", "ResolveId"] {
            let s = section(&code, builder);
            assert!(
                s.contains("pub fn timeout(mut self, timeout: ::core::time::Duration) -> Self {"),
                "{builder}"
            );
            assert!(
                s.contains("self.options.headers.push((name.into(), value.into()));"),
                "{builder}"
            );
        }
    }

    #[test]
    fn send_by_call_kind() {
        let code = emitted("yandex.cloud.demo.v1.WidgetService");
        assert!(section(&code, "Get").contains("pub async fn send(self) -> ::yc_sdk::Result<super::Widget> {\n<super::GetWidgetRequest as ::yc_sdk::__private::Validate>::validate(&self.request)?;\nself.client.unary(\"/yandex.cloud.demo.v1.WidgetService/Get\", self.request, self.options).await"));
        let create = section(&code, "Create");
        assert!(create.contains(
            "-> ::yc_sdk::Result<::yc_sdk::Operation<super::CreateWidgetMetadata, super::Widget>>"
        ));
        assert!(create.contains("self.client.operation(\"/yandex.cloud.demo.v1.WidgetService/Create\", self.request, self.options, ::yc_sdk::__private::unpack::<super::CreateWidgetMetadata>, ::yc_sdk::__private::unpack::<super::Widget>).await"));
        let delete = section(&code, "Delete");
        assert!(
            delete.contains("::yc_sdk::Operation<super::DeleteWidgetMetadata, ()>")
                && delete.contains("::yc_sdk::__private::unpack_unit).await")
        );
        assert!(section(&code, "Touch").contains("::yc_sdk::Operation<(), super::Widget>"));
        let legacy = section(&code, "Legacy");
        assert!(legacy.contains("::yc_sdk::Operation<::prost_types::Any, ::prost_types::Any>"));
        assert!(
            legacy.contains(
                "::yc_sdk::__private::unpack_raw, ::yc_sdk::__private::unpack_raw).await"
            )
        );
        let watch = section(&code, "Watch");
        assert!(
            watch.contains("-> ::yc_sdk::Result<::yc_sdk::BoxStream<super::Widget>>")
                && watch.contains("self.client.server_streaming(")
        );
        let upload = section(&code, "Upload");
        assert!(upload.contains(
            "requests: ::core::option::Option<::yc_sdk::__private::RequestStream<super::Chunk>>,"
        ));
        assert!(upload.contains("pub fn requests(mut self, requests: impl ::yc_sdk::Stream<Item = super::Chunk> + ::core::marker::Send + 'static) -> Self {\nself.requests = ::core::option::Option::Some(::std::boxed::Box::pin(requests));"));
        assert!(upload.contains("self.client.client_streaming(\"/yandex.cloud.demo.v1.WidgetService/Upload\", self.requests, self.options).await"));
        assert!(
            !upload.contains("validate("),
            "stream items are not validated"
        );
        let chat = section(&code, "Chat");
        assert!(
            chat.contains("-> ::yc_sdk::Result<::yc_sdk::BoxStream<super::Chunk>>")
                && chat.contains("self.client.bidi_streaming(")
        );
        // `google.protobuf.Empty` request: no field, a literal `()`.
        let ping = section(&code, "Ping");
        assert!(!ping.contains("request:") && ping.contains("self.client.unary(\"/yandex.cloud.demo.v1.WidgetService/Ping\", (), self.options)"));
        assert!(code.contains("Ping { client: self.inner.clone(), options:"));
    }

    #[test]
    fn paging_and_resolve_id() {
        let code = emitted("yandex.cloud.demo.v1.WidgetService");
        let list = section(&code, "List");
        assert!(list.contains("pub fn items(self) -> ::yc_sdk::BoxStream<super::Widget> {\nself.client.items(\"/yandex.cloud.demo.v1.WidgetService/List\", self.request, self.options, list_paging())"));
        assert!(
            list.contains(
                "pub fn pages(self) -> ::yc_sdk::BoxStream<super::ListWidgetsResponse> {"
            )
        );
        assert!(code.contains("fn list_paging() -> ::yc_sdk::__private::Paging<super::ListWidgetsRequest, super::ListWidgetsResponse, super::Widget> {\nfn set_page_token(request: &mut super::ListWidgetsRequest, token: ::std::string::String) {\nrequest.page_token = token;\n}\nfn split(response: super::ListWidgetsResponse) -> (::std::string::String, ::std::vec::Vec<super::Widget>) {\n(response.next_page_token, response.widgets)\n}"));
        assert!(code.contains("validate: ::core::option::Option::Some(<super::ListWidgetsRequest as ::yc_sdk::__private::Validate>::validate) }"));
        assert!(!section(&code, "Get").contains("pub fn items("));

        let resolve = section(&code, "ResolveId");
        assert!(resolve.contains("pub fn name(mut self, name: impl ::core::convert::Into<::std::string::String>) -> Self {"));
        assert!(resolve.contains("pub fn folder_id("));
        for skipped in ["filter", "page_token", "page_size"] {
            assert!(
                !resolve.contains(&format!("pub fn {skipped}(")),
                "{skipped}"
            );
        }
        assert!(resolve.contains("fn set_filter(request: &mut super::ListWidgetsRequest, filter: ::std::string::String) {\nrequest.filter = filter;\n}\nfn id_name(item: &super::Widget) -> (&str, &str) {\n(&item.id, &item.name)\n}"));
        assert!(
            resolve
                .contains("missing_field(\"yandex.cloud.demo.v1.ListWidgetsRequest\", \"name\")")
        );
        assert!(resolve.contains("self.client.resolve_id(\"/yandex.cloud.demo.v1.WidgetService/List\", self.request, self.name, self.options, list_paging(), set_filter, id_name).await"));

        let code = emitted("yandex.cloud.demo.v1.PagingCasesService");
        assert!(code.contains("validate: ::core::option::Option::None }"));
        assert!(!code.contains("ResolveId"));
        assert!(!section(&code, "TwoLists").contains("pub fn items("));
        assert!(section(&code, "Find").contains("pub fn items("));
    }
}
