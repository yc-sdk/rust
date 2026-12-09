//! Rust identifiers, following the rules of prost-build so that the emitter and prost agree.

use heck::{ToSnakeCase, ToUpperCamelCase};

/// Builder methods that a field setter must not shadow; such setters get the `_field` suffix.
pub const RESERVED: &[&str] = &[
    "send",
    "timeout",
    "header",
    "idempotency_key",
    "items",
    "pages",
    "requests",
];

/// prost's rule: keywords become raw identifiers, `self`-like keywords get `_`, leading digit gets `_`.
pub fn sanitize(ident: &str) -> String {
    match ident {
        "as" | "break" | "const" | "continue" | "else" | "enum" | "false" | "fn" | "for" | "if"
        | "impl" | "in" | "let" | "loop" | "match" | "mod" | "move" | "mut" | "pub" | "ref"
        | "return" | "static" | "struct" | "trait" | "true" | "type" | "unsafe" | "use"
        | "where" | "while" | "dyn" | "abstract" | "become" | "box" | "do" | "final" | "macro"
        | "override" | "priv" | "typeof" | "unsized" | "virtual" | "yield" | "async" | "await"
        | "try" | "gen" => {
            format!("r#{ident}")
        }
        "_" | "super" | "self" | "Self" | "extern" | "crate" => format!("{ident}_"),
        s if s.starts_with(|c: char| c.is_numeric()) => format!("_{ident}"),
        _ => ident.to_string(),
    }
}

/// Field, module and method names: `ListOperations` → `list_operations`, `type` → `r#type`.
pub fn to_snake(s: &str) -> String {
    sanitize(&s.to_snake_case())
}

/// Type names: `instance_group` → `InstanceGroup`.
pub fn to_upper_camel(s: &str) -> String {
    sanitize(&s.to_upper_camel_case())
}

/// `InstanceService` → `InstanceClient`, `Recognizer` → `RecognizerClient`.
pub fn client_name(service: &str) -> String {
    let base = service.strip_suffix("Service").unwrap_or(service);
    format!("{}Client", base.to_upper_camel_case())
}

/// `InstanceService` → `instance_client`.
pub fn client_module(service: &str) -> String {
    to_snake(&client_name(service))
}

/// Builder setter for a field or oneof: prost's field name, `_field` suffix for reserved names.
pub fn setter_name(field: &str) -> String {
    let snake = field.to_snake_case();
    if RESERVED.contains(&snake.as_str()) {
        format!("{snake}_field")
    } else {
        sanitize(&snake)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prost_rules() {
        assert_eq!(to_snake("ListOperations"), "list_operations");
        assert_eq!(to_snake("Move"), "r#move");
        assert_eq!(to_snake("type"), "r#type");
        assert_eq!(to_snake("self"), "self_");
        assert_eq!(to_upper_camel("instance_group"), "InstanceGroup");
        assert_eq!(to_upper_camel("ListOperations"), "ListOperations");
    }

    #[test]
    fn clients() {
        assert_eq!(client_name("InstanceService"), "InstanceClient");
        assert_eq!(client_name("Recognizer"), "RecognizerClient");
        assert_eq!(client_module("IamTokenService"), "iam_token_client");
    }

    #[test]
    fn setters() {
        assert_eq!(setter_name("zone_ids"), "zone_ids");
        assert_eq!(setter_name("type"), "r#type");
        for name in RESERVED {
            assert_eq!(setter_name(name), format!("{name}_field"));
        }
    }
}
