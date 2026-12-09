//! `impl Validate` for messages with required fields (spec §4.7).

use std::collections::BTreeSet;
use std::fmt::Write as _;

use prost_reflect::{FileDescriptor, Kind, MessageDescriptor};

use crate::layout::Loc;
use crate::model::{Ext, field_message};
use crate::names::{to_snake, to_upper_camel};
use crate::types::TypeIndex;

const VALIDATE: &str = "::yc_sdk::__private::Validate";

/// `impl Validate` blocks for the validated messages of a group, to append to its module file.
pub fn emit(
    files: &[FileDescriptor],
    loc: &Loc,
    index: &TypeIndex,
    ext: &Ext,
    validated: &BTreeSet<String>,
) -> Result<String, String> {
    let mut messages = Vec::new();
    for file in files {
        for m in file.messages() {
            collect(&m, &mut messages);
        }
    }
    let mut out = String::new();
    for m in messages
        .iter()
        .filter(|m| validated.contains(m.full_name()))
    {
        out += &message(m, loc, index, ext, validated)?;
    }
    Ok(out)
}

fn collect(m: &MessageDescriptor, out: &mut Vec<MessageDescriptor>) {
    if m.is_map_entry() {
        return;
    }
    out.push(m.clone());
    for nested in m.child_messages() {
        collect(&nested, out);
    }
}

fn message(
    m: &MessageDescriptor,
    loc: &Loc,
    index: &TypeIndex,
    ext: &Ext,
    validated: &BTreeSet<String>,
) -> Result<String, String> {
    let validated_type = |f: &prost_reflect::FieldDescriptor| -> Result<Option<String>, String> {
        match field_message(f) {
            Some(t) if validated.contains(t.full_name()) => {
                Ok(Some(index.path(t.full_name(), loc, 0)?))
            }
            _ => Ok(None),
        }
    };
    let mut body = String::new();
    for field in m.fields() {
        if field.containing_oneof().is_some_and(|o| !o.is_synthetic()) {
            continue;
        }
        let ident = to_snake(field.name());
        if ext.is_required(&field) {
            let missing = if field.supports_presence() {
                format!("self.{ident}.is_none()")
            } else if field.is_list()
                || field.is_map()
                || matches!(field.kind(), Kind::String | Kind::Bytes)
            {
                format!("self.{ident}.is_empty()")
            } else {
                match field.kind() {
                    Kind::Bool => format!("!self.{ident}"),
                    Kind::Double | Kind::Float => format!("self.{ident} == 0.0"),
                    _ => format!("self.{ident} == 0"),
                }
            };
            writeln!(
                body,
                "if {missing} {{\nreturn ::core::result::Result::Err(::yc_sdk::__private::missing_field(\"{}\", \"{}\"));\n}}",
                m.full_name(),
                field.name()
            )
            .unwrap();
        }
        if let Some(ty) = validated_type(&field)? {
            let call = format!("<{ty} as {VALIDATE}>::validate(v)?;");
            if field.is_map() {
                writeln!(body, "for v in self.{ident}.values() {{\n{call}\n}}").unwrap();
            } else if field.is_list() {
                writeln!(body, "for v in &self.{ident} {{\n{call}\n}}").unwrap();
            } else {
                writeln!(
                    body,
                    "if let ::core::option::Option::Some(v) = &self.{ident} {{\n{call}\n}}"
                )
                .unwrap();
            }
        }
    }
    for oneof in m.oneofs().filter(|o| !o.is_synthetic()) {
        let ty = format!(
            "{}::{}",
            index.scope(m.full_name(), loc, 0)?,
            to_upper_camel(oneof.name())
        );
        let mut arms = Vec::new();
        for field in oneof.fields() {
            if let Some(field_ty) = validated_type(&field)? {
                arms.push((
                    format!(
                        "::core::option::Option::Some({ty}::{}(v))",
                        to_upper_camel(field.name())
                    ),
                    field_ty,
                ));
            }
        }
        let ident = to_snake(oneof.name());
        match arms.as_slice() {
            [] => {}
            [(pattern, field_ty)] => writeln!(
                body,
                "if let {pattern} = &self.{ident} {{\n<{field_ty} as {VALIDATE}>::validate(v)?;\n}}"
            )
            .unwrap(),
            _ => {
                writeln!(body, "match &self.{ident} {{").unwrap();
                for (pattern, field_ty) in &arms {
                    writeln!(
                        body,
                        "{pattern} => <{field_ty} as {VALIDATE}>::validate(v)?,"
                    )
                    .unwrap();
                }
                writeln!(body, "_ => {{}}\n}}").unwrap();
            }
        }
    }
    Ok(format!(
        "impl {VALIDATE} for {} {{\nfn validate(&self) -> ::yc_sdk::Result<()> {{\n{body}::core::result::Result::Ok(())\n}}\n}}\n",
        index.path(m.full_name(), loc, 0)?
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{model, testing};

    fn emitted(loc: &Loc) -> String {
        let pool = testing::pool();
        let groups = testing::groups(&pool);
        let index = TypeIndex::new(&groups);
        let ext = model::Ext::from_pool(&pool).unwrap();
        let validated = model::validated(&pool, &ext);
        emit(&groups[loc], loc, &index, &ext, &validated).unwrap()
    }

    #[test]
    fn presence_checks() {
        let code = emitted(&Loc::new("demo", &["v1"]));
        let missing = |m: &str, f: &str| {
            format!(
                " {{\nreturn ::core::result::Result::Err(::yc_sdk::__private::missing_field(\"yandex.cloud.demo.v1.{m}\", \"{f}\"));"
            )
        };
        for (condition, m, f) in [
            ("if self.name.is_empty()", "Widget.Part", "name"),
            (
                "if self.folder_id.is_empty()",
                "CreateWidgetRequest",
                "folder_id",
            ),
            ("if self.spec.is_none()", "CreateWidgetRequest", "spec"),
            ("if self.cores == 0", "Spec", "cores"),
            ("if self.color == 0", "Spec", "color"),
            ("if !self.public", "Spec", "public"),
        ] {
            let expected = format!("{condition}{}", missing(m, f));
            assert!(
                code.contains(&expected),
                "missing:\n{expected}\nin:\n{code}"
            );
        }
        assert!(
            !code.contains("image_id"),
            "required inside a oneof is ignored"
        );
        assert!(code.contains("impl ::yc_sdk::__private::Validate for widget::Part {\nfn validate(&self) -> ::yc_sdk::Result<()> {"));
    }

    #[test]
    fn presence_checks_of_scalar_kinds() {
        let pool = testing::pool_with(&[(
            "yandex/cloud/kinds/v1/kinds.proto",
            "syntax = \"proto3\";\npackage yandex.cloud.kinds.v1;\nimport \"yandex/cloud/validation.proto\";\nmessage K {\n\
             optional string os = 1 [(yandex.cloud.required) = true];\n\
             optional bytes ob = 2 [(yandex.cloud.required) = true];\n\
             bytes b = 3 [(yandex.cloud.required) = true];\n\
             double d = 4 [(yandex.cloud.required) = true];\n\
             float f = 5 [(yandex.cloud.required) = true];\n\
             map<string, string> m = 6 [(yandex.cloud.required) = true];\n\
             repeated string l = 7 [(yandex.cloud.required) = true];\n}\n",
        )])
        .unwrap();
        let loc = Loc::new("kinds", &["v1"]);
        let groups = testing::groups(&pool);
        let index = TypeIndex::new(&groups);
        let ext = model::Ext::from_pool(&pool).unwrap();
        let validated = model::validated(&pool, &ext);
        let code = emit(&groups[&loc], &loc, &index, &ext, &validated).unwrap();
        for condition in [
            "if self.os.is_none()",
            "if self.ob.is_none()",
            "if self.b.is_empty()",
            "if self.d == 0.0",
            "if self.f == 0.0",
            "if self.m.is_empty()",
            "if self.l.is_empty()",
        ] {
            assert!(code.contains(condition), "missing {condition} in:\n{code}");
        }
    }

    #[test]
    fn recursion() {
        let code = emitted(&Loc::new("demo", &["v1"]));
        let call = |t: &str| format!("<{t} as ::yc_sdk::__private::Validate>::validate(v)?");
        for expected in [
            format!("for v in &self.parts {{\n{};", call("widget::Part")),
            format!(
                "if let ::core::option::Option::Some(v) = &self.spec {{\n{};",
                call("Spec")
            ),
            format!(
                "if let ::core::option::Option::Some(create_widget_request::Source::Part(v)) = &self.source {{\n{};",
                call("widget::Part")
            ),
            format!(
                "if let ::core::option::Option::Some(v) = &self.parent {{\n{};",
                call("Node")
            ),
            format!("for v in &self.children {{\n{};", call("Node")),
            format!("for v in self.leaves.values() {{\n{};", call("Leaf")),
            format!(
                "match &self.pick {{\n::core::option::Option::Some(node::Pick::A(v)) => {},\n::core::option::Option::Some(node::Pick::B(v)) => {},\n_ => {{}}\n}}",
                call("Leaf"),
                call("Leaf")
            ),
        ] {
            assert!(
                code.contains(&expected),
                "missing:\n{expected}\nin:\n{code}"
            );
        }
        for skipped in ["for Loop {", "for Chunk {", "for CreateWidgetMetadata {"] {
            assert!(!code.contains(skipped), "{skipped}");
        }
    }

    #[test]
    fn core_messages() {
        let code = emitted(&Loc::new("", &["operation"]));
        assert!(code.contains("impl ::yc_sdk::__private::Validate for GetOperationRequest {"));
        assert!(!code.contains("for Operation {"));
    }
}
