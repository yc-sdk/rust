use std::fmt;

/// An error returned by the SDK.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// A field marked `(yandex.cloud.required)` in the API is not set.
    MissingRequiredField {
        /// Full proto name of the message, e.g. `yandex.cloud.compute.v1.GetInstanceRequest`.
        message: &'static str,
        /// Proto name of the field, e.g. `instance_id`.
        field: &'static str,
    },
}

/// `Result` with [`Error`] as the default error type.
pub type Result<T, E = Error> = core::result::Result<T, E>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::MissingRequiredField { message, field } => {
                write!(f, "required field `{field}` of `{message}` is not set")
            }
        }
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_names_message_and_field() {
        let e = Error::MissingRequiredField {
            message: "yandex.cloud.demo.v1.GetWidgetRequest",
            field: "widget_id",
        };
        assert_eq!(
            e.to_string(),
            "required field `widget_id` of `yandex.cloud.demo.v1.GetWidgetRequest` is not set"
        );
    }
}
