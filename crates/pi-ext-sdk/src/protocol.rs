#[cfg(test)]
use serde_json::json;
use serde_json::{Map, Value};

use crate::error::{Error, code};

pub const PROTOCOL_VERSION: i64 = 1;

#[derive(Debug)]
pub(crate) enum Incoming {
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    Response {
        id: Value,
        result: Result<Value, Error>,
    },
}

pub(crate) fn parse(line: &str) -> Result<Incoming, (Value, Error)> {
    let value: Value = serde_json::from_str(line)
        .map_err(|err| (Value::Null, Error::new(code::PARSE_ERROR, err.to_string())))?;
    let Value::Object(mut obj) = value else {
        return Err(invalid(Value::Null, "message is not an object"));
    };
    let id = obj.remove("id");
    let method = obj.remove("method");
    let params = obj.remove("params").unwrap_or(Value::Null);
    match (id, method) {
        (Some(id), Some(Value::String(method))) => Ok(Incoming::Request { id, method, params }),
        (None, Some(Value::String(method))) => Ok(Incoming::Notification { method, params }),
        (Some(id), None) => Ok(Incoming::Response {
            result: response_result(&mut obj),
            id,
        }),
        (id, _) => Err(invalid(id.unwrap_or(Value::Null), "missing method")),
    }
}

fn response_result(obj: &mut Map<String, Value>) -> Result<Value, Error> {
    match obj.remove("error") {
        Some(err) if !err.is_null() => Err(Error::from_json(&err)),
        _ => Ok(obj.remove("result").unwrap_or(Value::Null)),
    }
}

fn invalid(id: Value, message: &str) -> (Value, Error) {
    (id, Error::new(code::INVALID_REQUEST, message))
}

#[derive(serde::Serialize)]
struct Message<'a> {
    jsonrpc: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    method: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    params: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<Value>,
}

impl Message<'_> {
    fn encode(self) -> String {
        serde_json::to_string(&self).expect("JSON-RPC message contains only JSON values")
    }
}

pub(crate) fn call(id: Option<u64>, method: &str, params: Value) -> String {
    Message {
        jsonrpc: "2.0",
        id: id.map(Value::from).as_ref(),
        method: Some(method),
        params: Some(params),
        result: None,
        error: None,
    }
    .encode()
}

pub(crate) fn response(id: &Value, result: Result<Value, Error>) -> String {
    let (result, error) = match result {
        Ok(value) => (Some(value), None),
        Err(err) => (None, Some(err.to_json())),
    };
    Message {
        jsonrpc: "2.0",
        id: Some(id),
        method: None,
        params: None,
        result,
        error,
    }
    .encode()
}

/// Key used to match ids of either JSON type (`1` and `"1"` stay distinct).
pub(crate) fn id_key(id: &Value) -> String {
    id.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_distinguish_notifications_and_null_params() {
        assert_eq!(
            call(None, "events.message", Value::Null),
            r#"{"jsonrpc":"2.0","method":"events.message","params":null}"#
        );
        assert_eq!(
            call(Some(7), "session.appendEntry", json!({"data": ["a", null]})),
            r#"{"jsonrpc":"2.0","id":7,"method":"session.appendEntry","params":{"data":["a",null]}}"#
        );
    }

    #[test]
    fn responses_preserve_ids_and_payloads() {
        let id = json!("1");
        let result = json!({"tasks": [{"subject": "a\n\"b\"", "metadata": null}]});
        assert_eq!(
            response(&id, Ok(result)),
            r#"{"jsonrpc":"2.0","id":"1","result":{"tasks":[{"subject":"a\n\"b\"","metadata":null}]}}"#
        );
        assert_eq!(
            response(&json!(2), Ok(Value::Null)),
            r#"{"jsonrpc":"2.0","id":2,"result":null}"#
        );
        let error = Error::invalid_params("bad task").with_data(json!({"id": 3}));
        assert_eq!(
            response(&Value::Null, Err(error)),
            r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32602,"message":"bad task","data":{"id":3}}}"#
        );
    }

    #[test]
    fn classifies_messages() {
        let req = parse(r#"{"jsonrpc":"2.0","id":3,"method":"event","params":{}}"#).unwrap();
        assert!(matches!(req, Incoming::Request { ref method, .. } if method == "event"));
        let note = parse(r#"{"jsonrpc":"2.0","method":"exit"}"#).unwrap();
        assert!(matches!(
            note,
            Incoming::Notification {
                params: Value::Null,
                ..
            }
        ));
        let err = parse(r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32001,"message":"no UI"}}"#);
        let Ok(Incoming::Response {
            result: Err(err), ..
        }) = err
        else {
            panic!("expected error response");
        };
        assert!(err.is_no_ui());
        assert!(parse("not json").is_err());
    }
}
