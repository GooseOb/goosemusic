//! Readers for the raw `serde_json::Value` responses of provider APIs that do
//! not use typed clients.

use serde_json::Value;

pub(super) fn as_str(value: Option<&Value>) -> &str {
    value.and_then(Value::as_str).unwrap_or_default()
}

pub(super) fn field_str<'a>(value: &'a Value, key: &str) -> &'a str {
    as_str(value.get(key))
}

pub(super) fn text_field(value: &Value, key: &str) -> String {
    field_str(value, key).to_owned()
}

pub(super) fn array(value: Option<&Value>) -> &[Value] {
    value.and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

pub(super) fn array_field<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    array(value.get(key))
}
